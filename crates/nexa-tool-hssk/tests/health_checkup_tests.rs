//! Comprehensive unit and integration tests for the `health-checkup` clinical module.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use tempfile::tempdir;

use nexa_batch::mode::{ExecutionMode, LiveConfirmation};
use nexa_batch::operation::{BatchMode, BatchOperation, CoercedRow};
use nexa_batch::runner::{BatchRunner, Callbacks, RunOptions};
use nexa_platform::CancellationToken;
use nexa_platform::api::transport::ApiTransport;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::{Language, MessageCode, RowStatus};
use nexa_platform::http::HttpThrottleConfig;
use nexa_platform::storage::{LedgerState, SqliteStore, StateStore, ledger_namespace};
use nexa_tabular::excel::coerce::coerce_row;
use nexa_tabular::excel::failed_rows::{FailedRowEntry, write_failed_rows};
use nexa_tabular::excel::reader::{CellValue, OFFICIAL_FACILITY_COLUMN_HEADER, RawRow, read_rows};
use nexa_tabular::excel::template::{
    TemplateMode, TemplateOptions, make_template, make_template_with_catalogs,
};
use nexa_tabular::mapping::{MappingConfig, filter_delete_mapping, parse_mapping_for_schema};
use nexa_tabular::schema::{RecordSchema, is_valid_target};

use nexa_tool_hssk::auth::ProfileData;
use nexa_tool_hssk::catalogs::{
    BUILTIN_EXAM_OBJECTS, BUILTIN_JOBS, CATALOG_KEY_EXAM_OBJECTS, CATALOG_KEY_JOBS,
    CATALOG_KEY_PROVINCES_NEW, CATALOG_KEY_WARDS_NEW, builtin_provinces_and_wards,
};
use nexa_tool_hssk::health_checkup::HealthCheckupModule;
use nexa_tool_hssk::health_checkup::api::{
    CREATE_PATH, CatalogCache, DELETE_4210_PATH, EXAM_OBJECT_PATH, HEALTHCHECK_DETAILS_PATH,
    ICD10_PATH, JOBS_PATH, PATIENT_DETAIL_PATH, PATIENT_INSURANCE_PATH, PROVINCES_NEW_PATH,
    SEARCH_PATH, TYPE_EXAM_PATH, WARDS_NEW_PATH, delete_checkup_record, fetch_patient_detail,
    fetch_patient_insurance, normalize_vi, sync_create_checkup,
};
use nexa_tool_hssk::health_checkup::builder::{
    self, parse_blood_abo, parse_blood_rh, parse_gender_id, parse_grade, vn_date_to_utc_iso,
};
use nexa_tool_hssk::health_checkup::ops::HealthCheckupDeleteOp;
use nexa_tool_hssk::health_checkup::schema::{HEALTH_CHECKUP_FIELDS, HEALTH_CHECKUP_SCHEMA};
use nexa_tool_hssk::traits::{ClinicalModule, NavGroup};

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
        Poll::Pending => panic!("mock transport future unexpectedly returned Poll::Pending"),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum RecordedCall {
    Get {
        path: String,
        query: Vec<(String, String)>,
    },
    PostJson {
        path: String,
        body: Value,
    },
    PostMultipart {
        path: String,
        fields: Vec<(String, String)>,
    },
}

struct MockTransport {
    replies: VecDeque<Result<Value, NexaError>>,
    calls: Vec<RecordedCall>,
}

impl MockTransport {
    fn with_json(items: Vec<Value>) -> Self {
        Self {
            replies: items.into_iter().map(Ok).collect(),
            calls: Vec::new(),
        }
    }

    fn count_gets(&self, target_path: &str) -> usize {
        self.calls
            .iter()
            .filter(|c| matches!(c, RecordedCall::Get { path, .. } if path == target_path))
            .count()
    }
}

#[async_trait::async_trait]
impl ApiTransport for MockTransport {
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, NexaError> {
        self.calls.push(RecordedCall::Get {
            path: path.to_string(),
            query: query
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect(),
        });
        self.replies
            .pop_front()
            .unwrap_or_else(|| panic!("MockTransport ran out of replies on GET {path}"))
    }

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        self.calls.push(RecordedCall::PostJson {
            path: path.to_string(),
            body: body.clone(),
        });
        self.replies
            .pop_front()
            .unwrap_or_else(|| panic!("MockTransport ran out of replies on POST {path}"))
    }

    async fn put_json(&mut self, _path: &str, _body: &Value) -> Result<Value, NexaError> {
        unreachable!("health_checkup does not use PUT")
    }

    async fn delete_json(&mut self, _path: &str) -> Result<Value, NexaError> {
        unreachable!("health_checkup does not use DELETE")
    }

    async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.calls.push(RecordedCall::PostMultipart {
            path: path.to_string(),
            fields: fields
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect(),
        });
        self.replies
            .pop_front()
            .unwrap_or_else(|| panic!("MockTransport ran out of replies on MULTIPART {path}"))
    }

    fn is_cancelled(&self) -> bool {
        false
    }
}

fn default_mapping() -> MappingConfig {
    let module = HealthCheckupModule;
    parse_mapping_for_schema(
        module.default_mapping_yaml(),
        None,
        module.schema(),
        "default-health-checkup",
    )
    .expect("default health-checkup YAML must validate cleanly")
}

fn test_profile() -> ProfileData {
    ProfileData {
        display_name: "BS. Nguyễn Văn Chủ".to_string(),
        username: "tyt_27084_admin".to_string(),
        healthfacilities_id: Some("27084".to_string()),
        captured_at: 0.0,
        ..Default::default()
    }
}

fn minimal_valid_row(cccd: &str) -> CoercedRow {
    let mut values = BTreeMap::new();
    values.insert("citizenIdentification".to_string(), json!(cccd));
    values.insert("fullname".to_string(), json!("Nguyễn Văn An"));
    values.insert("examinationDate".to_string(), json!("17/06/2026"));
    values.insert("diseases".to_string(), json!(["Z00.0"]));
    values.insert("healthType".to_string(), json!("Loại I"));
    values.insert("doctorName".to_string(), json!("BS. Nguyễn Thị Hoa"));
    values.insert(
        "finishExaminationDate".to_string(),
        json!("17/06/2026 17:00:00"),
    );
    CoercedRow {
        row_index: 4,
        raw: IndexMap::new(),
        values,
        errors: Vec::new(),
        warnings: Vec::new(),
    }
}

#[test]
fn module_metadata_schema_completeness_and_default_yaml_validate() {
    let module = HealthCheckupModule;
    assert_eq!(module.id(), "health-checkup");
    assert_eq!(module.nav_group(), NavGroup::ClinicalWorkflow);
    assert_eq!(module.display_name(Language::Vi), "Kết quả khám sức khỏe");
    assert_eq!(module.display_name(Language::En), "Health Checkup Results");
    assert!(
        module
            .default_update_overlay_yaml()
            .contains("medicalRecordId")
    );
    assert!(module.default_update_overlay_yaml().contains("Mã hồ sơ"));

    let caps = module.capabilities();
    assert!(caps.supports_create);
    assert!(!caps.supports_update);
    assert!(caps.supports_delete);
    assert!(!caps.supports_export);
    assert!(caps.supports_autofill);

    for lang in [Language::Vi, Language::En] {
        let guide = module.user_guide(lang);
        assert_eq!(guide.len(), 4);
        assert!(
            guide
                .iter()
                .all(|g| !g.heading.is_empty() && !g.body.is_empty())
        );
    }

    let mapping = default_mapping();
    assert!(!mapping.search.allow_create_patient);
    assert_eq!(mapping.identifier.column, "Số CCCD/Mã định danh công dân*");
    assert_eq!(mapping.header_row, 1);
    assert_eq!(mapping.columns.len(), 103);

    // 4-row official layout + catalog keys
    assert_eq!(HEALTH_CHECKUP_SCHEMA.fields().len(), 153);
    let layout = HEALTH_CHECKUP_SCHEMA
        .official_4row_layout()
        .expect("health-checkup must expose official_4row_layout");
    assert_eq!(layout.columns.len(), 107);
    assert_eq!(layout.sections.len(), 5);
    assert_eq!(layout.sub_groups.len(), 17);
    let mut mapped_keys_seen = std::collections::BTreeSet::new();
    for col in layout.columns {
        if let Some(ck) = col.canonical_key {
            assert!(
                mapping.columns.contains_key(ck),
                "layout canonical_key '{ck}' missing from mapping.columns"
            );
            assert!(
                mapped_keys_seen.insert(ck),
                "duplicate layout canonical_key '{ck}'"
            );
        }
    }
    assert_eq!(mapped_keys_seen.len(), mapping.columns.len());
    let grade_cols: Vec<usize> = layout
        .columns
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            matches!(
                c.dropdown,
                nexa_tabular::schema::OfficialColumnDropdown::Inline { options, strict: true }
                    if options == ["1", "2", "3", "4", "5"]
            )
            .then_some(i)
        })
        .collect();
    assert_eq!(
        grade_cols,
        vec![
            21, 24, 26, 28, 30, 32, 34, 36, 38, 41, 48, 55, 60, 63, 66, 100
        ]
    );
    assert_eq!(
        module.template_catalog_keys(),
        &[
            CATALOG_KEY_EXAM_OBJECTS,
            CATALOG_KEY_PROVINCES_NEW,
            CATALOG_KEY_WARDS_NEW,
            CATALOG_KEY_JOBS,
        ]
    );
    assert!(
        module
            .build_template_catalog_data(&HashMap::new(), None)
            .is_some()
    );

    // Every labH01..labH39, otherLabAfp/Cea/Psa, internalMedicineDoctor, and all 15 *Doctor fields must be registered
    for n in 1..=39 {
        let code = format!("labH{n:02}");
        assert!(
            is_valid_target(&HEALTH_CHECKUP_SCHEMA, &code),
            "missing schema target {code}"
        );
    }
    for extra_target in [
        "internalMedicineDoctor",
        "otherLabAfp",
        "otherLabCea",
        "otherLabPsa",
    ] {
        assert!(
            is_valid_target(&HEALTH_CHECKUP_SCHEMA, extra_target),
            "missing schema target {extra_target}"
        );
    }
    for doc in [
        "heartDoctor",
        "respiratoryDoctor",
        "digestDoctor",
        "urologyDoctor",
        "osteoarthritisDoctor",
        "nerveDoctor",
        "mentalDoctor",
        "endocrineDoctor",
        "bloodDoctor",
        "surgeryDoctor",
        "maternityDoctor",
        "eyeDoctor",
        "earNoseThroatDoctor",
        "toothDoctor",
        "dermatologyDoctor",
    ] {
        assert!(
            is_valid_target(&HEALTH_CHECKUP_SCHEMA, doc),
            "missing doctor schema target {doc}"
        );
    }

    // medicalRecordId must be registered in schema for Delete/Autofill overlay
    assert!(is_valid_target(&HEALTH_CHECKUP_SCHEMA, "medicalRecordId"));
    assert_eq!(
        HEALTH_CHECKUP_SCHEMA
            .field_by_id("medicalRecordId")
            .map(|f| f.api_path),
        Some("medicalRecordId")
    );

    // Create supported; Update rejected; Delete requires overlay medicalRecordId
    assert!(
        module
            .make_batch_op(BatchMode::Create, mapping.clone())
            .is_ok()
    );
    assert!(matches!(
        module.make_batch_op(BatchMode::Update, mapping.clone()),
        Err(NexaError::Config(_))
    ));
    assert!(matches!(
        module.make_batch_op(BatchMode::Delete, mapping),
        Err(NexaError::Config(_))
    ));

    let delete_merged = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        Some(module.default_update_overlay_yaml()),
        module.schema(),
        "default-health-checkup-delete",
    )
    .expect("default health-checkup + delete overlay YAML must validate cleanly");
    assert!(matches!(
        module.make_batch_op(BatchMode::Update, delete_merged.clone()),
        Err(NexaError::Config(_))
    ));
    let delete_op = module
        .make_batch_op(BatchMode::Delete, delete_merged)
        .expect("Delete mode must succeed with overlay mapping");
    assert_eq!(delete_op.tool_id(), "hssk");
    assert_eq!(delete_op.workflow_id(), "health-checkup");
    assert_eq!(delete_op.mode(), BatchMode::Delete);
    assert!(!delete_op.uses_ledger());
}

#[test]
fn template_four_row_and_failed_rows_one_row_round_trip_cleanly() {
    let dir = tempdir().unwrap();
    let module = HealthCheckupModule;
    let mapping = default_mapping();
    let tpl_path = dir.path().join("hc_template.xlsx");
    let catalogs_data = module
        .build_template_catalog_data(&HashMap::new(), Some("03/12/2026".to_string()))
        .unwrap();

    make_template_with_catalogs(
        &tpl_path,
        &mapping,
        &HEALTH_CHECKUP_SCHEMA,
        Some(&catalogs_data),
        TemplateOptions {
            mode: TemplateMode::Create,
            examples: true,
            protect: false,
            brand_label: Some("HSSK"),
        },
    )
    .unwrap();

    // Read back 4-row official template: zero warnings, zero coercion errors/warnings on example rows
    let mut warnings = Vec::new();
    let rows = read_rows(&tpl_path, &mapping, Some(|m| warnings.push(m))).unwrap();
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].row_index, 5);
    assert_eq!(rows[1].row_index, 6);

    let headers = &rows[0].headers;
    assert_eq!(headers.len(), 107);
    assert_eq!(headers[0], "TT");
    assert_eq!(headers[1], "Họ và tên*");
    assert_eq!(headers[4], "Số CCCD/Mã định danh công dân*");
    assert!(headers.iter().any(|h| h == "KHÁM NỘI KHOA > Bác sỹ khám"));
    assert!(headers.iter().any(|h| h == "KHÁM NGOẠI KHOA > Phân loại"));
    assert!(
        headers
            .iter()
            .any(|h| h == "Xét nghiệm nước tiểu > Hồng cầu")
    );
    assert!(headers.iter().any(|h| h == "Các xét nghiệm khác"));

    let mut coerced_rows = Vec::new();
    for raw in &rows {
        let coerced = coerce_row(raw, &mapping, &HEALTH_CHECKUP_SCHEMA);
        assert!(
            coerced.ok(),
            "example row {} coercion errors: {:?}",
            raw.row_index,
            coerced.errors
        );
        assert!(
            coerced.warnings.is_empty(),
            "example row {} unexpected warnings: {:?}",
            raw.row_index,
            coerced.warnings
        );
        coerced_rows.push(coerced);
    }

    // Full round-trip into builder::build on example row 0
    let mut transport = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "objectId": 100, "codeVi": "100", "nameVi": "Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc" }] }),
        json!({ "data": [{ "icd10Id": 88, "codeVi": "Z00.0", "nameVi": "Khám tổng quát" }] }),
        json!({ "data": [] }), // healthcheck-details -> fallback
    ]);
    let mut catalogs = CatalogCache::new();
    let existing = json!({
        "patientId": 1001,
        "medicalIdentifierCode": "HS1001",
        "fullname": "Nguyễn Văn An",
        "birthday": "1990-05-14T17:00:00.000Z",
        "genderId": "male",
        "identification": "001090012345",
        "newCurrentProvinceId": "24",
        "newCurrentWardId": "09334",
        "jobId": 4
    })
    .as_object()
    .unwrap()
    .clone();
    let built = block_on_ready(builder::build(
        &coerced_rows[0],
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&test_profile()),
        &mut catalogs,
        &mut transport,
    ))
    .unwrap();
    assert_eq!(built.payload["medicalRecords"]["reasonCode"], json!(100));
    assert_eq!(built.payload["medicalRecords"]["healthType"], json!(1));
    assert_eq!(
        built.payload["medicalRecordsBodyParts"][0]["recordingUser"],
        json!("BS. Nguyễn Nội")
    );

    // Write failed_rows.xlsx (1-row header format) and read it back with the exact same mapping
    let failed_path = dir.path().join("failed_rows.xlsx");
    let entries = vec![FailedRowEntry {
        raw_row: &rows[0],
        diagnostic: "Test diagnostic".to_string(),
    }];
    write_failed_rows(&failed_path, &entries).unwrap().unwrap();

    let mut failed_warnings = Vec::new();
    let re_read = read_rows(&failed_path, &mapping, Some(|m| failed_warnings.push(m))).unwrap();
    assert_eq!(re_read.len(), 1);
    assert_eq!(re_read[0].row_index, 2);
    assert_eq!(
        re_read[0].cell_str("Số CCCD/Mã định danh công dân*"),
        rows[0].cell_str("Số CCCD/Mã định danh công dân*")
    );
    assert_eq!(failed_warnings.len(), 1);
    assert_eq!(failed_warnings[0].code, MessageCode::LogUnmappedColumns);
}

#[test]
fn zero_weight_height_produces_null_bmi_and_soft_warnings() {
    let mapping = default_mapping();
    let mut cells: IndexMap<String, CellValue> = IndexMap::new();
    for header in mapping.columns.keys() {
        cells.insert(header.clone(), CellValue::Empty);
    }
    cells.insert(
        "Số CCCD/Mã định danh công dân*".into(),
        CellValue::String("001090012345".into()),
    );
    cells.insert(
        "Họ và tên*".into(),
        CellValue::String("Nguyễn Văn An".into()),
    );
    cells.insert("Ngày khám*".into(), CellValue::String("17/06/2026".into()));
    cells.insert("Chiều cao (cm)*".into(), CellValue::Float(0.0));
    cells.insert("Cân nặng (kg)*".into(), CellValue::Float(0.0));
    cells.insert(
        "Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)".into(),
        CellValue::String("Z00.0".into()),
    );
    cells.insert("Phân loại sức khỏe*".into(), CellValue::String("1".into()));
    cells.insert(
        "Bác sĩ kết luận*".into(),
        CellValue::String("BS. Hoa".into()),
    );
    cells.insert(
        "Ngày kết luận*".into(),
        CellValue::String("17/06/2026".into()),
    );
    let raw = RawRow::new(4, mapping.columns.keys().cloned().collect(), cells);
    let coerced = coerce_row(&raw, &mapping, &HEALTH_CHECKUP_SCHEMA);
    assert!(coerced.ok(), "errors: {:?}", coerced.errors);
    assert!(coerced.warnings.len() >= 2);
    assert!(!coerced.values.contains_key("bmi"));

    let mut transport = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "icd10Id": 999, "codeVi": "Z00.0", "nameVi": "Khám sức khỏe chung" }] }),
        json!({ "data": [] }), // healthcheck-details -> static fallback
    ]);
    let mut catalogs = CatalogCache::new();
    let existing = json!({
        "patientId": 1001,
        "medicalIdentifierCode": "HS1001",
        "fullname": "Nguyễn Văn An",
        "birthday": "1990-05-14T17:00:00.000Z",
        "genderId": "male",
        "identification": "001090012345"
    })
    .as_object()
    .unwrap()
    .clone();

    let built = block_on_ready(builder::build(
        &coerced,
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&test_profile()),
        &mut catalogs,
        &mut transport,
    ))
    .unwrap();

    assert_eq!(built.payload["medicalRecords"]["weight"], Value::Null);
    assert_eq!(built.payload["medicalRecords"]["height"], Value::Null);
    assert_eq!(
        built.payload["medicalPatientDetails"]["weight"],
        Value::Null
    );
    assert_eq!(
        built.payload["medicalPatientDetails"]["height"],
        Value::Null
    );
    assert_eq!(built.payload["medicalPatientDetails"]["bmi"], Value::Null);
}

#[test]
fn full_nine_key_dto_snapshot_and_field_normalizers() {
    // Field value parsers
    assert_eq!(parse_grade(Some(&json!("Loại I")), "t").unwrap(), json!(1));
    assert_eq!(parse_grade(Some(&json!("iv")), "t").unwrap(), json!(4));
    assert_eq!(parse_grade(Some(&json!(5)), "t").unwrap(), json!(5));
    assert_eq!(parse_blood_abo(Some(&json!("AB"))).unwrap(), json!("4"));
    assert_eq!(parse_blood_abo(Some(&json!("O"))).unwrap(), json!("3"));
    assert_eq!(parse_blood_rh(Some(&json!("Dương"))).unwrap(), json!(1));
    assert_eq!(parse_blood_rh(Some(&json!("Rh-"))).unwrap(), json!(2));
    assert_eq!(parse_gender_id(Some(&json!("Nam"))).unwrap(), json!("male"));
    assert_eq!(parse_gender_id(Some(&json!("2"))).unwrap(), json!("female"));
    assert_eq!(
        vn_date_to_utc_iso("15/05/1990").as_deref(),
        Some("1990-05-14T17:00:00.000Z")
    );
    assert_eq!(
        vn_date_to_utc_iso("01/03/2000").as_deref(),
        Some("2000-02-29T17:00:00.000Z")
    );
    assert_eq!(
        vn_date_to_utc_iso("01/01/2000").as_deref(),
        Some("1999-12-31T17:00:00.000Z")
    );

    let mapping = default_mapping();
    let mut row = minimal_valid_row("001090012345");
    row.values.insert("weight".into(), json!(65.0));
    row.values.insert("height".into(), json!(170.0));
    row.values.insert("bmi".into(), json!("22.49"));
    row.values.insert("physicalType".into(), json!("Loại 1"));
    row.values.insert("heartType".into(), json!("II"));
    row.values.insert("eyeDesc".into(), json!("Cận nhẹ 1.0D"));
    row.values.insert("eyeDoctor".into(), json!("BS. Mắt"));
    row.values.insert("upperJawDesc".into(), json!("Tốt"));
    row.values.insert("bloodAbo".into(), json!("O"));
    row.values.insert("bloodRh".into(), json!("Rh+"));
    row.values.insert("labH01".into(), json!("4.9"));
    row.values
        .insert("labH37".into(), json!("Tim phổi bình thường"));
    row.values
        .insert("otherTestName".into(), json!("CRP định lượng"));
    row.values
        .insert("otherTestValue".into(), json!("1.2 mg/L"));
    row.values
        .insert("otherImageName".into(), json!("Siêu âm tuyến giáp"));
    row.values
        .insert("otherImageValue".into(), json!("Không thấy bất thường"));
    row.values
        .insert("reasonCode".into(), json!("Khám định kỳ công ty"));

    let mut transport = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "objectId": 42, "codeVi": "KSK", "nameVi": "Khám định kỳ công ty" }] }),
        json!({ "data": [{ "icd10Id": 88, "codeVi": "Z00.0", "nameVi": "Khám tổng quát" }] }),
        json!({ "data": [
            { "serviceId": 1, "serviceCode": "H01", "indexName": "Hồng cầu", "orderNumber": 1, "unit": "T/L", "isDelete": false },
            { "serviceId": 1, "serviceCode": "H99", "indexName": "Deleted", "orderNumber": 2, "unit": null, "isDelete": true },
            { "serviceId": 6, "serviceCode": "H37", "indexName": "X-quang ngực", "orderNumber": 37, "unit": null, "isDelete": false }
        ] }),
    ]);
    let mut catalogs = CatalogCache::new();
    let existing_patient: Map<String, Value> = json!({
        "patientId": 5001,
        "medicalIdentifierCode": "MIC5001",
        "fullname": "Nguyễn Văn An",
        "birthday": "1990-05-14T17:00:00.000Z",
        "genderId": "male",
        "identification": "001090012345",
        "identificationDate": "2021-04-14T17:00:00.000Z",
        "identificationPlace": "Cục CSQLHC",
        "newCurrentProvinceId": 1,
        "newCurrentWardId": 10,
        "newProvinceId": 1,
        "newWardId": 10,
        "caregiverName": null
    })
    .as_object()
    .unwrap()
    .clone();
    let insurance: Vec<Map<String, Value>> = vec![
        json!({
            "patientId": 5001,
            "healthInsuranceNumber": "DN4010123456789",
            "fromDate": null,
            "toDate": null,
            "healthfacilitiesId": "27084",
            "fiveYearsDate": null,
            "isActive": true
        })
        .as_object()
        .unwrap()
        .clone(),
    ];

    let built = block_on_ready(builder::build(
        &row,
        &mapping,
        Some(&existing_patient),
        &insurance,
        None,
        Some(&test_profile()),
        &mut catalogs,
        &mut transport,
    ))
    .unwrap();
    let dto = &built.payload;

    // 9 top-level keys (defaults: typeOfExamination=100, blank examinationHour & reasonsMedicalexamination)
    assert_eq!(dto.as_object().unwrap().len(), 9);
    assert_eq!(dto["medicalRecordId"], Value::Null);
    assert_eq!(dto["formDonThuoc"], json!([]));
    assert_eq!(
        dto["medicalRecords"]["examinationDate"],
        json!("17-06-2026")
    );
    assert_eq!(dto["medicalRecords"]["examinationHour"], Value::Null);
    assert_eq!(dto["medicalRecords"]["typeOfExamination"], json!(100));
    assert_eq!(
        dto["medicalRecords"]["reasonsMedicalexamination"],
        Value::Null
    );
    assert_eq!(dto["medicalRecords"]["reasonCode"], json!(42));
    assert_eq!(dto["medicalRecords"]["physicalType"], json!(1));
    assert_eq!(dto["medicalRecords"]["heartType"], json!(2));
    assert_eq!(dto["medicalRecords"]["bloodAbo"], json!("3"));
    assert_eq!(dto["medicalRecords"]["bloodRh"], json!(1));
    assert_eq!(dto["medicalRecords"]["healthType"], json!(1));
    assert_eq!(dto["medicalRecords"]["isOccupationalDisease"], json!(false));
    assert_eq!(dto["medicalRecords"]["occupationalRiskId"], Value::Null);
    assert_eq!(dto["medicalPatientDetails"]["bmi"], json!("22.49"));

    // Body parts: only Excel-filled organs emit (eye + hamTren = 2; blank organs omitted)
    let parts = dto["medicalRecordsBodyParts"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    let eye = parts
        .iter()
        .find(|p| p["bodyPartName"] == "khamcoQuan.Mat")
        .expect("capital M khamcoQuan.Mat");
    assert_eq!(eye["description"], json!("Cận nhẹ 1.0D"));
    assert_eq!(eye["recordingUser"], json!("BS. Mắt"));
    let upper_jaw = parts
        .iter()
        .find(|p| p["bodyPartName"] == "khamcoQuan.hamTren")
        .expect("khamcoQuan.hamTren present");
    assert_eq!(upper_jaw["description"], json!("Tốt"));
    for omitted in [
        "khamcoQuan.tuanHoan",
        "khamcoQuan.hoHap",
        "khamcoQuan.hamDuoi",
    ] {
        assert!(
            !parts.iter().any(|p| p["bodyPartName"] == omitted),
            "blank organ {omitted} must be omitted instead of auto-filled"
        );
    }

    // Labs & imaging
    let cls = &dto["formKhamCanLamSang"];
    assert_eq!(cls["CBCS"].as_array().unwrap().len(), 1);
    assert_eq!(cls["CBCS"][0]["value"], json!("4.9"));
    assert_eq!(cls["CBCS"][0]["disable"], json!(true));
    assert_eq!(cls["otherTests"][0]["indexName"], json!("CRP định lượng"));
    assert_eq!(cls["otherTests"][0]["disable"], Value::Null);
    assert_eq!(cls["serviceImages"].as_array().unwrap().len(), 2);
    assert_eq!(cls["serviceImages"][0]["file"], json!([]));
    assert_eq!(cls["serviceImages"][0]["disable"], json!(true));
    assert_eq!(cls["serviceImages"][1]["disable"], json!(false));
    assert_eq!(cls["serviceImages"][1]["file"], json!([]));

    // PatientInfo & Insurance
    assert_eq!(
        dto["patientInfo"]["citizenIdentification"],
        json!("001090012345")
    );
    assert_eq!(dto["patientInfo"]["newResidentProvinceId"], json!(1));
    assert_eq!(dto["patientInfo"]["newResidentWardId"], json!(10));
    assert_eq!(dto["patientInfo"]["currentProvinceId"], Value::Null);
    assert_eq!(dto["patientInfo"]["isActive"], json!(true));
    assert_eq!(dto["patientInfo"]["createdProfile"], json!(0));
    assert_eq!(
        dto["patientInsuranceInfo"]["healthInsuranceNumber"],
        json!("DN4010123456789")
    );

    // With explicit examinationHour: "08:00" -> dd/MM/yyyy HH:mm:ss
    let mut mapping_with_hr = mapping;
    mapping_with_hr
        .defaults
        .medical_record_info
        .insert("examinationHour".to_string(), json!("08:00"));
    let built_with_hr = block_on_ready(builder::build(
        &row,
        &mapping_with_hr,
        Some(&existing_patient),
        &insurance,
        None,
        Some(&test_profile()),
        &mut catalogs,
        &mut transport,
    ))
    .unwrap();
    assert_eq!(
        built_with_hr.payload["medicalRecords"]["examinationDate"],
        json!("17/06/2026 08:00:00")
    );
    assert_eq!(
        built_with_hr.payload["medicalRecords"]["examinationHour"],
        json!("08:00")
    );

    // Second build reused CatalogCache (zero extra GETs!)
    assert_eq!(transport.count_gets(TYPE_EXAM_PATH), 1);
    assert_eq!(transport.count_gets(EXAM_OBJECT_PATH), 1);
    assert_eq!(transport.count_gets(ICD10_PATH), 1);
    assert_eq!(transport.count_gets(HEALTHCHECK_DETAILS_PATH), 1);
    assert_eq!(transport.count_gets(PROVINCES_NEW_PATH), 0);
    assert_eq!(transport.count_gets(WARDS_NEW_PATH), 0);
    assert_eq!(transport.count_gets(JOBS_PATH), 0);

    // Zero-PII payload validation rejects extra keys without leaking cell text
    let mut bad = built.payload.clone();
    bad["medicalRecords"]["secretPiiKey"] = json!("SENSITIVE_VALUE_999");
    let err = HEALTH_CHECKUP_SCHEMA.validate_payload(&bad).unwrap_err();
    assert!(!err.to_string().contains("SENSITIVE_VALUE_999"));
}

#[test]
fn allow_create_patient_false_vs_true_with_2025_admin_catalogs() {
    let mapping_strict = default_mapping();
    let row = minimal_valid_row("001090099999");

    // 1. allow_create_patient == false -> RowStatus::NoPatient
    let mut op_strict = HealthCheckupModule
        .make_batch_op_with_profile(BatchMode::Create, mapping_strict, Some(test_profile()))
        .unwrap();
    let mut t_strict = MockTransport::with_json(vec![json!({ "content": [] })]);
    let prep_strict = block_on_ready(op_strict.prepare_row(&row, &mut t_strict)).unwrap();
    assert_eq!(
        prep_strict.early_outcome.as_ref().unwrap().status,
        RowStatus::NoPatient
    );

    // 2. allow_create_patient == true -> creates new citizen resolving 2025 province/ward & jobs
    let mut mapping_create = default_mapping();
    mapping_create.search.allow_create_patient = true;
    let mut op_create = HealthCheckupModule
        .make_batch_op_with_profile(BatchMode::Create, mapping_create, Some(test_profile()))
        .unwrap();

    let mut new_row = minimal_valid_row("001090099999");
    new_row
        .values
        .insert("birthday".into(), json!("15/05/1990"));
    new_row.values.insert("genderId".into(), json!("Nữ"));
    new_row
        .values
        .insert("newCurrentProvinceId".into(), json!("Hà Nội"));
    new_row
        .values
        .insert("newCurrentWardId".into(), json!("Hoàn Kiếm"));
    new_row
        .values
        .insert("currentAddress".into(), json!("Số 1 Tràng Tiền"));
    new_row.values.insert("jobId".into(), json!("Công chức"));

    let mut t_create = MockTransport::with_json(vec![
        json!({ "content": [] }), // search -> not found
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }), // healthcheck-details -> fallback
        json!({ "data": [{ "provinceId": "01", "nameVi": "Thành phố Hà Nội" }] }),
        json!({ "data": [{ "wardId": "00001", "nameVi": "Phường Hoàn Kiếm" }] }),
        json!({ "data": [{ "jobId": 7, "nameVi": "Công chức" }] }),
    ]);

    let prep_create = block_on_ready(op_create.prepare_row(&new_row, &mut t_create)).unwrap();
    assert!(prep_create.early_outcome.is_none());
    let pi = &prep_create.payload["patientInfo"];
    assert_eq!(pi["patientId"], Value::Null);
    assert_eq!(pi["birthday"], json!("1990-05-14T17:00:00.000Z"));
    assert_eq!(pi["genderId"], json!("female"));
    assert_eq!(pi["newCurrentProvinceId"], json!("01"));
    assert_eq!(pi["newCurrentWardId"], json!("00001"));
    assert_eq!(pi["newResidentProvinceId"], json!("01"));
    assert_eq!(pi["newResidentWardId"], json!("00001"));
    assert_eq!(pi["residentAddress"], json!("Số 1 Tràng Tiền"));
    assert_eq!(pi["jobId"], json!(7));
}

#[test]
fn batch_runner_dry_run_live_code_10000_failure_and_isolated_ledger() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store = SqliteStore::open_in_memory().unwrap();
    let module = HealthCheckupModule;
    let mapping = default_mapping();

    // Generate example template workbook (2 valid rows)
    let input_path = dir.path().join("hc_input.xlsx");
    make_template(
        module.schema(),
        &mapping,
        TemplateMode::Create,
        &input_path,
        true,
        false,
    )
    .unwrap();
    let raw_rows =
        read_rows::<fn(nexa_platform::events::Msg)>(&input_path, &mapping, None).unwrap();
    let mut dry_op = module
        .make_batch_op_with_profile(BatchMode::Create, mapping.clone(), Some(test_profile()))
        .unwrap();
    let key1 = dry_op.dedup_key(&raw_rows[0]);
    let key2 = dry_op.dedup_key(&raw_rows[1]);
    assert_eq!(key1, "001090012345|17/06/2026");
    assert_eq!(key2, "001188054321|17/06/2026");

    // Pre-mark other-module ledger for key1 -> MUST NOT skip health-checkup!
    store
        .mark_done("other-module", &key1, Some("1"), Some("888"), 100.0)
        .unwrap();

    // 1. Dry-run (Limit = 1): writes 9-key payload JSON, does NOT POST create
    let mut dry_transport = MockTransport::with_json(vec![
        json!({ "content": [{ "patientId": 101, "identification": "001090012345", "fullname": "Nguyễn Văn An" }] }),
        json!({ "data": {
            "patientId": 101,
            "identification": "001090012345",
            "fullname": "Nguyễn Văn An",
            "newCurrentProvinceId": 24,
            "newCurrentWardId": 9334,
            "newProvinceId": 24,
            "newWardId": 9334,
            "jobId": 4
        } }),
        json!({ "data": [] }), // insurance
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "objectId": 100, "codeVi": "100", "nameVi": "Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc" }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }), // healthcheck-details
    ]);
    let dry_opts = RunOptions {
        input_path: input_path.clone(),
        mapping: mapping.clone(),
        mode: ExecutionMode::DryRun,
        limit: Some(1),
        settings: settings.clone(),
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };
    let dry_out = block_on_ready(BatchRunner::run(
        dry_op.as_mut(),
        module.schema(),
        &mut dry_transport,
        &store,
        &dry_opts,
        &Callbacks::default(),
    ))
    .unwrap();
    assert_eq!(dry_out.summary.count(RowStatus::DryRunOk), 1);
    assert!(dry_out.run_dir.join("payloads/row_5.json").is_file());
    assert!(
        !dry_transport
            .calls
            .iter()
            .any(|c| matches!(c, RecordedCall::PostMultipart { .. }))
    );

    // 2. Live run over 2 rows:
    //    Row 1 -> HTTP 200 code 200 (CREATED + ledger done)
    //    Row 2 -> HTTP 200 code 10000 (FAILED, NOT CREATED, ledger remains Pending!)
    let mut live_op = module
        .make_batch_op_with_profile(BatchMode::Create, mapping.clone(), Some(test_profile()))
        .unwrap();
    let mut live_transport = MockTransport::with_json(vec![
        // Row 1 prepare
        json!({ "content": [{ "patientId": 101, "identification": "001090012345", "fullname": "Nguyễn Văn An" }] }),
        json!({ "data": {
            "patientId": 101,
            "identification": "001090012345",
            "fullname": "Nguyễn Văn An",
            "newCurrentProvinceId": 24,
            "newCurrentWardId": 9334,
            "newProvinceId": 24,
            "newWardId": 9334,
            "jobId": 4
        } }),
        json!({ "data": [] }),
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "objectId": 100, "codeVi": "100", "nameVi": "Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc" }, { "objectId": 104, "codeVi": "104", "nameVi": "Khám sức khỏe theo yêu cầu" }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }),
        // Row 1 multipart create -> success
        json!({ "code": 200, "data": { "medicalRecordId": 77701 } }),
        // Row 2 prepare (CatalogCache already holds typeExam, exam_objects, icd10 Z00.0, and healthcheck-details!)
        json!({ "content": [{ "patientId": 102, "identification": "001188054321", "fullname": "Trần Thị Bình" }] }),
        json!({ "data": {
            "patientId": 102,
            "identification": "001188054321",
            "fullname": "Trần Thị Bình",
            "newCurrentProvinceId": 24,
            "newCurrentWardId": 9334,
            "newProvinceId": 24,
            "newWardId": 9334,
            "jobId": 8
        } }),
        json!({ "data": [] }),
        // Row 2 multipart create -> HTTP 200 with code == 10000
        json!({ "code": 10000, "message": "Dữ liệu không hợp lệ" }),
    ]);
    let live_opts = RunOptions {
        input_path,
        mapping,
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };
    let live_out = block_on_ready(BatchRunner::run(
        live_op.as_mut(),
        module.schema(),
        &mut live_transport,
        &store,
        &live_opts,
        &Callbacks::default(),
    ))
    .unwrap();

    assert_eq!(live_out.summary.created(), 1);
    assert_eq!(live_out.summary.count(RowStatus::Failed), 1);
    assert!(live_out.has_failed_rows_xlsx);
    let ledger_ns = ledger_namespace("hssk", "health-checkup");
    assert_eq!(ledger_ns, "hssk:health-checkup");
    assert_eq!(
        store.get_state(&ledger_ns, &key1).unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(store.get_state("health-checkup", &key1).unwrap(), None);
    assert_eq!(
        store
            .lookup_record_id(&ledger_ns, &key1)
            .unwrap()
            .as_deref(),
        Some("77701")
    );
    // Code 10000 failure MUST NOT mark ledger done!
    assert_eq!(
        store.get_state(&ledger_ns, &key2).unwrap(),
        Some(LedgerState::Pending)
    );

    // Verify multipart calls hit CREATE_PATH with "dto" JSON
    let multiparts: Vec<&Vec<(String, String)>> = live_transport
        .calls
        .iter()
        .filter_map(|c| match c {
            RecordedCall::PostMultipart { path, fields } if path == CREATE_PATH => Some(fields),
            _ => None,
        })
        .collect();
    assert_eq!(multiparts.len(), 2);
    assert_eq!(multiparts[0][0].0, "dto");
    let parsed_dto: Value = serde_json::from_str(&multiparts[0][0].1).unwrap();
    assert_eq!(parsed_dto["patientInfo"]["patientId"], json!(101));

    // Suppress unused imports check if any
    let _ = SEARCH_PATH;
    let _ = PATIENT_DETAIL_PATH;
    let _ = PATIENT_INSURANCE_PATH;
}

#[test]
fn delete_template_generates_valid_two_column_workbook() {
    let dir = tempdir().unwrap();
    let module = HealthCheckupModule;
    let merged = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        Some(module.default_update_overlay_yaml()),
        module.schema(),
        "hc-delete-template",
    )
    .unwrap();
    let tpl_path = dir.path().join("hc_delete_template.xlsx");

    make_template(
        &HEALTH_CHECKUP_SCHEMA,
        &merged,
        TemplateMode::Delete,
        &tpl_path,
        true,
        false,
    )
    .unwrap();

    let delete_mapping = filter_delete_mapping(&merged).unwrap();
    let mut warnings = Vec::new();
    let rows = read_rows(&tpl_path, &delete_mapping, Some(|m| warnings.push(m))).unwrap();
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].headers,
        vec![
            "Số CCCD/Mã định danh công dân*".to_string(),
            "Mã hồ sơ".to_string()
        ]
    );
    for raw in &rows {
        let coerced = coerce_row(raw, &delete_mapping, &HEALTH_CHECKUP_SCHEMA);
        assert!(
            coerced.ok(),
            "delete template example row {} errors: {:?}",
            raw.row_index,
            coerced.errors
        );
    }
}

#[test]
fn delete_op_prepare_row_rejects_missing_null_and_blank_record_id() {
    let module = HealthCheckupModule;
    let merged = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        Some(module.default_update_overlay_yaml()),
        module.schema(),
        "hc-delete-prepare",
    )
    .unwrap();
    let delete_mapping = filter_delete_mapping(&merged).unwrap();
    let mut op = HealthCheckupDeleteOp::new(delete_mapping);
    let mut transport = MockTransport::with_json(vec![]);

    for bad_val in [None, Some(Value::Null), Some(json!("   "))] {
        let mut values = BTreeMap::new();
        values.insert("citizenIdentification".to_string(), json!("001090012345"));
        if let Some(v) = bad_val {
            values.insert("medicalRecordId".to_string(), v);
        }
        let row = CoercedRow {
            row_index: 4,
            raw: IndexMap::new(),
            values,
            errors: Vec::new(),
            warnings: Vec::new(),
        };
        let prepared = block_on_ready(op.prepare_row(&row, &mut transport)).unwrap();
        let early = prepared
            .early_outcome
            .expect("blank medicalRecordId must return early Invalid");
        assert_eq!(early.status, RowStatus::Invalid);
        assert!(
            early
                .msgs
                .iter()
                .any(|m| m.code == MessageCode::RowRecordIdBlank)
        );
    }
    assert!(
        transport.calls.is_empty(),
        "prepare_row must not call fetch_record_detail or any network API"
    );
}

#[test]
fn delete_op_dry_run_and_live_record_only_with_code_10000_check() {
    assert_eq!(
        DELETE_4210_PATH,
        "/api/v1/medical-record/medical-record/medical-record-4210/delete-medical-record"
    );

    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store = SqliteStore::open_in_memory().unwrap();
    let module = HealthCheckupModule;
    let merged = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        Some(module.default_update_overlay_yaml()),
        module.schema(),
        "hc-delete-e2e",
    )
    .unwrap();
    let delete_mapping = filter_delete_mapping(&merged).unwrap();

    // Build an input workbook with 3 rows:
    //  Row 2: valid medicalRecordId 77701 -> Deleted in Live
    //  Row 3: valid medicalRecordId 77702 -> HTTP 200 with code == 10000 -> Failed in Live
    //  Row 4: blank medicalRecordId       -> Invalid (RowRecordIdBlank / required missing)
    let make_raw = |row_index: usize, cccd: &str, record_id: &str| {
        let mut cells = IndexMap::new();
        cells.insert(
            "Số CCCD/Mã định danh công dân*".to_string(),
            cccd.to_string(),
        );
        cells.insert("Mã hồ sơ".to_string(), record_id.to_string());
        RawRow::from_strings(row_index, cells)
    };
    let r2 = make_raw(2, "001090012345", "77701");
    let r3 = make_raw(3, "001188054321", "77702");
    let r4 = make_raw(4, "001095000003", "");
    let input_path = dir.path().join("delete_input.xlsx");
    write_failed_rows(
        &input_path,
        &[
            FailedRowEntry {
                raw_row: &r2,
                diagnostic: String::new(),
            },
            FailedRowEntry {
                raw_row: &r3,
                diagnostic: String::new(),
            },
            FailedRowEntry {
                raw_row: &r4,
                diagnostic: String::new(),
            },
        ],
    )
    .unwrap()
    .unwrap();

    // 1. DryRun: writes payload JSON with zero delete POSTs (and zero network calls)
    let mut dry_op = module
        .make_batch_op(BatchMode::Delete, delete_mapping.clone())
        .unwrap();
    let mut dry_transport = MockTransport::with_json(vec![]);
    let dry_opts = RunOptions {
        input_path: input_path.clone(),
        mapping: delete_mapping.clone(),
        mode: ExecutionMode::DryRun,
        limit: None,
        settings: settings.clone(),
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };
    let dry_out = block_on_ready(BatchRunner::run(
        dry_op.as_mut(),
        module.schema(),
        &mut dry_transport,
        &store,
        &dry_opts,
        &Callbacks::default(),
    ))
    .unwrap();
    assert_eq!(dry_out.summary.count(RowStatus::DryRunOk), 2);
    assert_eq!(dry_out.summary.count(RowStatus::Invalid), 1);
    assert!(dry_transport.calls.is_empty());

    let p2: Value = serde_json::from_str(
        &std::fs::read_to_string(dry_out.run_dir.join("payloads/row_2.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        p2,
        json!({
            "action": "delete",
            "medicalRecordId": 77701,
        })
    );

    // 2. Live: Row 2 -> code 200 (Deleted), Row 3 -> HTTP 200 code 10000 (Failed), Row 4 -> Invalid
    let mut live_op = module
        .make_batch_op(BatchMode::Delete, delete_mapping.clone())
        .unwrap();
    let mut live_transport = MockTransport::with_json(vec![
        json!({ "code": 200, "message": "Thành công" }),
        json!({ "code": 10000, "message": "Không tìm thấy hồ sơ" }),
    ]);
    let live_opts = RunOptions {
        input_path,
        mapping: delete_mapping,
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };
    let live_out = block_on_ready(BatchRunner::run(
        live_op.as_mut(),
        module.schema(),
        &mut live_transport,
        &store,
        &live_opts,
        &Callbacks::default(),
    ))
    .unwrap();

    assert_eq!(live_out.summary.deleted(), 1);
    assert_eq!(live_out.summary.count(RowStatus::Failed), 1);
    assert_eq!(live_out.summary.count(RowStatus::Invalid), 1);
    assert!(live_out.has_failed_rows_xlsx);

    assert_eq!(
        live_transport.calls,
        vec![
            RecordedCall::PostJson {
                path: DELETE_4210_PATH.to_string(),
                body: json!({ "medicalRecordId": 77701 }),
            },
            RecordedCall::PostJson {
                path: DELETE_4210_PATH.to_string(),
                body: json!({ "medicalRecordId": 77702 }),
            },
        ]
    );

    // Delete mode does not write ledger entries
    assert_eq!(
        store
            .get_state(&ledger_namespace("hssk", "health-checkup"), "001090012345|")
            .unwrap(),
        None
    );
}

#[test]
fn catalogs_seeds_counts_contiguous_provinces_and_zero_test_entries() {
    assert_eq!(BUILTIN_EXAM_OBJECTS.len(), 24);
    assert_eq!(BUILTIN_JOBS.len(), 14);

    let (provinces, wards) = builtin_provinces_and_wards();
    assert_eq!(provinces.len(), 34);
    assert_eq!(wards.len(), 3321);

    let mut seen_blocks: Vec<&str> = Vec::new();
    for w in &wards {
        assert!(!w.province_name.to_ascii_lowercase().contains("test"));
        assert!(!w.ward_name.to_ascii_lowercase().contains("test"));
        if seen_blocks.last().copied() != Some(w.province_name.as_str()) {
            seen_blocks.push(w.province_name.as_str());
        }
    }
    assert_eq!(seen_blocks.len(), 34);
    assert!(provinces.iter().any(|p| p.name == "Thành phố Bắc Ninh"));
    assert!(
        wards
            .iter()
            .any(|w| w.province_name == "Thành phố Bắc Ninh" && w.ward_name == "Xã Liên Bão")
    );
}

#[test]
fn internal_medicine_doctor_fans_out_to_nine_parts_with_override_and_excludes_others() {
    let mapping = default_mapping();
    let mut row = minimal_valid_row("001090012345");
    row.values
        .insert("internalMedicineDoctor".into(), json!("BS. Nguyễn Nội"));
    row.values
        .insert("heartDoctor".into(), json!("BS. Tim Riêng"));
    row.values
        .insert("surgeryDoctor".into(), json!("BS. Ngoại"));

    let mut transport = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }),
    ]);
    let mut catalogs = CatalogCache::new();
    let existing = json!({
        "patientId": 101,
        "fullname": "Nguyễn Văn An",
        "identification": "001090012345"
    })
    .as_object()
    .unwrap()
    .clone();

    let built = block_on_ready(builder::build(
        &row,
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&test_profile()),
        &mut catalogs,
        &mut transport,
    ))
    .unwrap();

    let parts = built.payload["medicalRecordsBodyParts"].as_array().unwrap();

    let find_doc = |bp: &str| -> Option<String> {
        parts
            .iter()
            .find(|p| p["bodyPartName"] == bp)
            .and_then(|p| p["recordingUser"].as_str())
            .map(str::to_string)
    };

    // Per-system override takes precedence on tuanHoan
    assert_eq!(
        find_doc("khamcoQuan.tuanHoan").as_deref(),
        Some("BS. Tim Riêng")
    );
    // Remaining 8 internal medicine systems receive internalMedicineDoctor
    for bp in [
        "khamcoQuan.hoHap",
        "khamcoQuan.tieuHoa",
        "khamcoQuan.tietNieu",
        "khamcoQuan.coXuongKhop",
        "khamcoQuan.thanKinh",
        "khamcoQuan.tamThan",
        "khamcoQuan.noiTiet",
        "khamcoQuan.mau",
    ] {
        assert_eq!(
            find_doc(bp).as_deref(),
            Some("BS. Nguyễn Nội"),
            "expected internalMedicineDoctor on {bp}"
        );
    }
    assert_eq!(
        find_doc("khamcoQuan.ngoaiKhoa").as_deref(),
        Some("BS. Ngoại")
    );
    // Parts included solely due to recordingUser have null description when Excel cell is blank
    for bp in [
        "khamcoQuan.tuanHoan",
        "khamcoQuan.hoHap",
        "khamcoQuan.ngoaiKhoa",
    ] {
        let part = parts
            .iter()
            .find(|p| p["bodyPartName"] == bp)
            .unwrap_or_else(|| panic!("expected {bp} to be present"));
        assert_eq!(
            part["description"],
            Value::Null,
            "blank organ description for {bp} must stay null"
        );
    }
    // Non-internal-medicine parts never inherit internalMedicineDoctor and are omitted when blank
    for bp in [
        "khamcoQuan.sanPhuKhoa",
        "khamcoQuan.Mat",
        "khamcoQuan.taiMuiHong",
        "khamcoQuan.rangHamMat",
        "khamcoQuan.daLieu",
    ] {
        assert!(
            !parts.iter().any(|p| p["bodyPartName"] == bp),
            "unexpected blank non-internal-medicine part {bp}"
        );
    }
}

#[test]
fn other_labs_afp_cea_psa_and_default_other_names_emit_sequential_orders() {
    let mapping = default_mapping();
    let mut row = minimal_valid_row("001090012345");
    row.values.insert("otherLabAfp".into(), json!("3.2"));
    row.values.insert("otherLabCea".into(), json!("1.8"));
    row.values.insert("otherLabPsa".into(), json!("0.9"));
    row.values
        .insert("otherTestValue".into(), json!("Ferritin: 110 ng/ml"));
    row.values.insert(
        "otherImageValue".into(),
        json!("Siêu âm tuyến giáp bình thường"),
    );

    let mut transport = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [{ "serviceId": 6, "serviceCode": "H37", "indexName": "X-quang", "orderNumber": 1, "unit": null }] }),
    ]);
    let mut catalogs = CatalogCache::new();
    let existing = json!({
        "patientId": 101,
        "fullname": "Nguyễn Văn An",
        "identification": "001090012345"
    })
    .as_object()
    .unwrap()
    .clone();

    let built = block_on_ready(builder::build(
        &row,
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&test_profile()),
        &mut catalogs,
        &mut transport,
    ))
    .unwrap();

    let cls = &built.payload["formKhamCanLamSang"];
    let other_tests = cls["otherTests"].as_array().unwrap();
    assert_eq!(other_tests.len(), 4);
    assert_eq!(
        other_tests[0],
        json!({ "indexName": "AFP", "orderNumber": 1, "value": "3.2", "unit": "ng/ml", "disable": null })
    );
    assert_eq!(
        other_tests[1],
        json!({ "indexName": "CEA", "orderNumber": 2, "value": "1.8", "unit": "ng/ml", "disable": null })
    );
    assert_eq!(
        other_tests[2],
        json!({ "indexName": "PSA total", "orderNumber": 3, "value": "0.9", "unit": "ng/ml", "disable": null })
    );
    assert_eq!(
        other_tests[3],
        json!({ "indexName": "Các xét nghiệm khác", "orderNumber": 4, "value": "Ferritin: 110 ng/ml", "unit": null, "disable": null })
    );

    let imgs = cls["serviceImages"].as_array().unwrap();
    assert_eq!(imgs.len(), 2);
    assert_eq!(imgs[1]["indexName"], json!("Các chẩn đoán hình ảnh khác"));
    assert_eq!(imgs[1]["orderNumber"], json!(2));
    assert_eq!(imgs[1]["value"], json!("Siêu âm tuyến giáp bình thường"));
}

#[test]
fn catalog_cache_resolves_ksk_prefix_and_job_code_name_formats() {
    let mut transport = MockTransport::with_json(vec![
        json!({ "data": [
            { "objectId": 10, "codeVi": "10", "nameVi": "KCB BHYT: Tự đến KCB tại cơ sở KCB cấp cơ bản đối với các bệnh thuộc Phụ lục II ban hành kèm theo Thông tư số 01/2025/TT-BYT" },
            { "objectId": 580, "codeVi": "58", "nameVi": "Khám sức khỏe cho đối tượng chính sách" },
            { "objectId": 1040, "codeVi": "104", "nameVi": "KSK: Khám sức khỏe theo yêu cầu" }
        ] }),
        json!({ "data": [
            { "jobId": 40, "code": "04", "nameVi": "Công nhân" },
            { "jobId": 80, "nameVi": "Hành chính, sự nghiệp" }
        ] }),
    ]);
    let mut catalogs = CatalogCache::new();

    // Exact non-KSK-prefixed KCB BHYT description resolves cleanly against live catalog
    let obj_10 = block_on_ready(catalogs.resolve_exam_object(
        &mut transport,
        &json!("KCB BHYT: Tự đến KCB tại cơ sở KCB cấp cơ bản đối với các bệnh thuộc Phụ lục II ban hành kèm theo Thông tư số 01/2025/TT-BYT"),
    ))
    .unwrap();
    assert_eq!(obj_10, json!(10));

    // KSK: prefix stripped against live catalog without KSK: prefix
    let obj_58 = block_on_ready(catalogs.resolve_exam_object(
        &mut transport,
        &json!("KSK: Khám sức khỏe cho đối tượng chính sách"),
    ))
    .unwrap();
    assert_eq!(obj_58, json!(580));

    // Built-in fallback resolves code "100" directly even when omitted from live catalog
    let obj_100 = block_on_ready(catalogs.resolve_exam_object(
        &mut transport,
        &json!("KSK: Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc"),
    ))
    .unwrap();
    assert_eq!(obj_100, json!(100));

    // Job "04 - Công nhân" resolves via code ("04")
    let job_04 = block_on_ready(catalogs.resolve_job(&mut transport, "04 - Công nhân")).unwrap();
    assert_eq!(job_04, json!(40));

    // Job "08 - Hành chính, sự nghiệp" resolves via normalized name when live item lacks code
    let job_08 =
        block_on_ready(catalogs.resolve_job(&mut transport, "08 - Hành chính, sự nghiệp")).unwrap();
    assert_eq!(job_08, json!(80));
}

#[test]
fn health_checkup_builder_and_op_enforce_account_locked_facility_mismatch_guard() {
    let module = HealthCheckupModule;
    let mapping = default_mapping();
    let profile = test_profile(); // healthfacilities_id = "27084"
    let mut catalogs = CatalogCache::new();
    let existing = json!({
        "patientId": 101,
        "fullname": "Nguyễn Văn An",
        "identification": "079099000123"
    })
    .as_object()
    .unwrap()
    .clone();

    // 1. Blank Column DC -> passes builder, stamps profile CSYT
    let mut blank_row = minimal_valid_row("079099000123");
    blank_row.raw.insert(
        OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
        CellValue::Empty,
    );
    let mut t0 = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }),
    ]);
    let built_blank = block_on_ready(builder::build(
        &blank_row,
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&profile),
        &mut catalogs,
        &mut t0,
    ))
    .unwrap();
    assert_eq!(
        built_blank.payload["medicalRecords"]["healthfacilitiesId"],
        json!("27084")
    );

    // 2. Matching numeric/text Column DC -> passes builder (using cached catalogs), stamps profile CSYT
    let mut match_row = minimal_valid_row("079099000123");
    match_row.raw.insert(
        OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
        CellValue::Float(27084.0),
    );
    let built_match = block_on_ready(builder::build(
        &match_row,
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&profile),
        &mut catalogs,
        &mut t0,
    ))
    .unwrap();
    assert_eq!(
        built_match.payload["medicalRecords"]["healthfacilitiesId"],
        json!("27084")
    );

    // 3. Mismatched Column DC -> builder returns PayloadInvalid with RowFacilityMismatch (0 extra calls)
    let mut mismatch_row = minimal_valid_row("079099000123");
    mismatch_row.raw.insert(
        OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
        CellValue::String("99999".to_string()),
    );
    let mut t_mismatch = MockTransport::with_json(vec![]);
    let builder_err = block_on_ready(builder::build(
        &mismatch_row,
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&profile),
        &mut catalogs,
        &mut t_mismatch,
    ))
    .unwrap_err();
    match builder_err {
        NexaError::PayloadInvalid { msg, .. } => {
            assert_eq!(msg.code, MessageCode::RowFacilityMismatch);
            assert_eq!(msg.str_param("excel"), "99999");
            assert_eq!(msg.str_param("account"), "27084");
        }
        other => panic!("expected PayloadInvalid, got {other:?}"),
    }
    assert!(t_mismatch.calls.is_empty());

    // 4. HealthCheckupCreateOp::prepare_row fails before any search/API call
    let mut op = module
        .make_batch_op_with_profile(BatchMode::Create, mapping, Some(profile))
        .unwrap();
    let mut empty_transport = MockTransport::with_json(vec![]);
    let prep = block_on_ready(op.prepare_row(&mismatch_row, &mut empty_transport)).unwrap();
    let early = prep.early_outcome.expect("mismatched row must fail early");
    assert_eq!(early.status, RowStatus::Invalid);
    assert_eq!(early.msgs[0].code, MessageCode::RowFacilityMismatch);
    assert_eq!(early.msgs[0].str_param("excel"), "99999");
    assert_eq!(early.msgs[0].str_param("account"), "27084");
    assert!(
        empty_transport.calls.is_empty(),
        "mismatched facility row must make 0 network calls: {:?}",
        empty_transport.calls
    );
}

#[test]
fn dedup_key_normalizes_excel_datetime_and_string_dates_identically() {
    let mapping = default_mapping();
    let op = HealthCheckupModule
        .make_batch_op_with_profile(BatchMode::Create, mapping.clone(), Some(test_profile()))
        .unwrap();

    let dir = tempdir().unwrap();
    let tpl_path = dir.path().join("native_dt.xlsx");
    make_template(
        &HEALTH_CHECKUP_SCHEMA,
        &mapping,
        TemplateMode::Create,
        &tpl_path,
        true,
        false,
    )
    .unwrap();
    let tpl_rows = read_rows::<fn(nexa_platform::events::Msg)>(&tpl_path, &mapping, None).unwrap();
    let native_dt_cell = tpl_rows[0]
        .raw
        .get("Ngày khám*")
        .expect("template must include Ngày khám*")
        .clone();
    assert!(
        matches!(native_dt_cell, CellValue::DateTime(_)),
        "expected Excel native CellValue::DateTime, got {native_dt_cell:?}"
    );

    let date_cells = [
        native_dt_cell,
        CellValue::String("2026-06-17 08:30:00".to_string()),
        CellValue::String("2026-06-17".to_string()),
        CellValue::String("17/06/2026".to_string()),
        CellValue::String("17-06-2026".to_string()),
    ];

    for cell in date_cells {
        let mut cells = IndexMap::new();
        for header in mapping.columns.keys() {
            cells.insert(header.clone(), CellValue::Empty);
        }
        cells.insert(
            "Số CCCD/Mã định danh công dân*".to_string(),
            CellValue::String("001090012345".to_string()),
        );
        cells.insert(
            "Họ và tên*".to_string(),
            CellValue::String("Test".to_string()),
        );
        cells.insert("Ngày khám*".to_string(), cell);
        cells.insert("Cân nặng (kg)*".to_string(), CellValue::Float(60.0));
        cells.insert("Chiều cao (cm)*".to_string(), CellValue::Float(170.0));
        cells.insert(
            "Phân loại thể lực*".to_string(),
            CellValue::String("1".to_string()),
        );
        cells.insert(
            "Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)".to_string(),
            CellValue::String("Z00.0".to_string()),
        );
        cells.insert(
            "Phân loại sức khỏe*".to_string(),
            CellValue::String("1".to_string()),
        );
        cells.insert(
            "Bác sĩ kết luận*".to_string(),
            CellValue::String("BS".to_string()),
        );
        cells.insert(
            "Ngày kết luận*".to_string(),
            CellValue::String("17/06/2026".to_string()),
        );
        let raw = RawRow::new(5, mapping.columns.keys().cloned().collect(), cells);
        assert_eq!(op.dedup_key(&raw), "001090012345|17/06/2026");

        let coerced = coerce_row(&raw, &mapping, &HEALTH_CHECKUP_SCHEMA);
        assert!(coerced.ok(), "errors: {:?}", coerced.errors);
        let mut op_prep = HealthCheckupModule
            .make_batch_op_with_profile(BatchMode::Create, mapping.clone(), Some(test_profile()))
            .unwrap();
        let mut t = MockTransport::with_json(vec![json!({ "content": [] })]);
        let prep = block_on_ready(op_prep.prepare_row(&coerced, &mut t)).unwrap();
        assert_eq!(
            prep.early_outcome.as_ref().unwrap().status,
            RowStatus::NoPatient
        );
        assert_eq!(prep.dedup_key, "001090012345|17/06/2026");
    }

    // Also verify dedup_key_from_coerced when raw is empty and values["examinationDate"] is a string date
    for s in [
        "2026-06-17",
        "2026-06-17 00:00:00",
        "17-06-2026",
        "17/06/2026",
    ] {
        let mut row = minimal_valid_row("001090012345");
        row.values.insert("examinationDate".into(), json!(s));
        let mut op_prep = HealthCheckupModule
            .make_batch_op_with_profile(BatchMode::Create, mapping.clone(), Some(test_profile()))
            .unwrap();
        let mut t = MockTransport::with_json(vec![json!({ "content": [] })]);
        let prep = block_on_ready(op_prep.prepare_row(&row, &mut t)).unwrap();
        assert_eq!(prep.dedup_key, "001090012345|17/06/2026");
    }
}

#[test]
fn api_nfd_normalization_is_delete_filtering_code_10000_and_exam_type_fallback() {
    // 1. macOS NFD Vietnamese text normalizes identically to NFC
    assert_eq!(
        normalize_vi("Xa\u{0303} Lie\u{0302}n Ba\u{0303}o"),
        "xa lien bao"
    );
    assert_eq!(
        normalize_vi("Tha\u{0300}nh pho\u{0302}\u{0301} Ha\u{0300} No\u{0323}\u{0302}i"),
        "thanh pho ha noi"
    );
    assert_eq!(
        normalize_vi("Phu\u{031B}o\u{031B}\u{0300}ng Hoa\u{0300}n Kie\u{0302}\u{0301}m"),
        "phuong hoan kiem"
    );

    // 2. isDelete == true items are excluded across all CatalogCache getters
    let mut t = MockTransport::with_json(vec![
        json!({ "data": [
            { "id": 999, "groupType": 3, "code": "DEL", "nameVi": "Deleted Type", "isDelete": true },
            { "id": 100, "groupType": 3, "code": "KSK", "nameVi": "Khám sức khỏe", "isDelete": false }
        ] }),
        json!({ "data": [
            { "objectId": 580, "codeVi": "58", "nameVi": "Khám chính sách", "isDelete": true },
            { "objectId": 581, "codeVi": "58B", "nameVi": "Khám chính sách", "isDelete": false }
        ] }),
        json!({ "data": [
            { "icd10Id": 1, "codeVi": "Z00.0", "nameVi": "Deleted", "isDelete": true },
            { "icd10Id": 2, "codeVi": "Z00.0", "nameVi": "Active", "isDelete": false }
        ] }),
        json!({ "data": [
            { "provinceId": "01", "nameVi": "Thành phố Hà Nội", "isDelete": true },
            { "provinceId": "02", "nameVi": "Thành phố Hà Nội", "isDelete": false }
        ] }),
        json!({ "data": [
            { "wardId": "00001", "nameVi": "Phường Hoàn Kiếm", "isDelete": true },
            { "wardId": "00002", "nameVi": "Phường Hoàn Kiếm", "isDelete": false }
        ] }),
        json!({ "data": [
            { "jobId": 4, "code": "04", "nameVi": "Công nhân", "isDelete": true },
            { "jobId": 40, "code": "04", "nameVi": "Công nhân", "isDelete": false }
        ] }),
    ]);
    let mut cache = CatalogCache::new();
    assert!(
        block_on_ready(cache.resolve_exam_type(&mut t, &json!(999))).is_err(),
        "deleted exam type must not resolve"
    );
    assert_eq!(
        block_on_ready(cache.resolve_exam_object(&mut t, &json!("Khám chính sách"))).unwrap(),
        json!(581)
    );
    assert_eq!(
        block_on_ready(cache.resolve_icd10(&mut t, "Z00.0"))
            .unwrap()
            .icd10_id,
        json!(2)
    );
    assert_eq!(
        block_on_ready(cache.resolve_province(
            &mut t,
            "Tha\u{0300}nh pho\u{0302}\u{0301} Ha\u{0300} No\u{0323}\u{0302}i",
            "p"
        ))
        .unwrap(),
        json!("02")
    );
    assert_eq!(
        block_on_ready(cache.resolve_ward(
            &mut t,
            &json!("02"),
            "Phu\u{031B}o\u{031B}\u{0300}ng Hoa\u{0300}n Kie\u{0302}\u{0301}m",
            "w"
        ))
        .unwrap(),
        json!("00002")
    );
    assert_eq!(
        block_on_ready(cache.resolve_job(&mut t, "04 - Công nhân")).unwrap(),
        json!(40)
    );

    // 3. BUILTIN_EXAM_TYPES name fallback when live catalog returns empty or misses
    let mut t_empty = MockTransport::with_json(vec![json!({ "data": [] })]);
    let mut cache_empty = CatalogCache::new();
    assert_eq!(
        block_on_ready(cache_empty.resolve_exam_type(
            &mut t_empty,
            &json!("Kha\u{0301}m su\u{031B}\u{0301}c kho\u{0309}e đi\u{0323}nh ky\u{0300}")
        ))
        .unwrap(),
        15
    );
    assert_eq!(
        block_on_ready(cache_empty.resolve_exam_type(&mut t_empty, &json!("Khám sàng lọc")))
            .unwrap(),
        16
    );

    // 4. code == 10000 rejected on detail, insurance, and all CatalogCache GETs
    let err_body = json!({ "code": 10000, "message": "Session error" });
    let mut t_detail = MockTransport::with_json(vec![err_body.clone()]);
    assert!(matches!(
        block_on_ready(fetch_patient_detail(&mut t_detail, &json!(1))),
        Err(NexaError::ApiError { .. })
    ));
    let mut t_ins = MockTransport::with_json(vec![err_body.clone()]);
    assert!(matches!(
        block_on_ready(fetch_patient_insurance(&mut t_ins, &json!(1))),
        Err(NexaError::ApiError { .. })
    ));

    for idx in 0..7 {
        let mut t_err = MockTransport::with_json(vec![err_body.clone()]);
        let mut c = CatalogCache::new();
        let res = match idx {
            0 => block_on_ready(c.resolve_exam_type(&mut t_err, &json!(100))).map(|_| ()),
            1 => block_on_ready(c.resolve_exam_object(&mut t_err, &json!("100"))).map(|_| ()),
            2 => block_on_ready(c.get_healthcheck_details(&mut t_err)).map(|_| ()),
            3 => block_on_ready(c.resolve_icd10(&mut t_err, "Z00.0")).map(|_| ()),
            4 => block_on_ready(c.resolve_province(&mut t_err, "Hà Nội", "p")).map(|_| ()),
            5 => block_on_ready(c.resolve_ward(&mut t_err, &json!("01"), "Hoàn Kiếm", "w"))
                .map(|_| ()),
            _ => block_on_ready(c.resolve_job(&mut t_err, "04")).map(|_| ()),
        };
        assert!(
            matches!(res, Err(NexaError::ApiError { .. })),
            "catalog getter #{idx} must reject code 10000"
        );
    }
}

#[test]
fn builder_date_year_zero_hour_validation_other_image_order_and_partial_address() {
    // 1. Year 0 returns None without underflow
    assert_eq!(vn_date_to_utc_iso("01/01/0000"), None);
    assert_eq!(vn_date_to_utc_iso("0000-01-01"), None);

    let mapping = default_mapping();
    let existing = json!({
        "patientId": 101,
        "fullname": "Nguyễn Văn An",
        "identification": "001090012345",
        "newCurrentProvinceId": 24,
        "newCurrentWardId": null,
        "newProvinceId": 24,
        "newWardId": null
    })
    .as_object()
    .unwrap()
    .clone();

    // 2. Invalid seconds in examinationHour must fail
    let mut bad_hr_mapping = mapping.clone();
    bad_hr_mapping
        .defaults
        .medical_record_info
        .insert("examinationHour".to_string(), json!("08:30:abc"));
    let row = minimal_valid_row("001090012345");
    let mut t_bad = MockTransport::with_json(vec![]);
    let mut c_bad = CatalogCache::new();
    let err = block_on_ready(builder::build(
        &row,
        &bad_hr_mapping,
        Some(&existing),
        &[],
        None,
        Some(&test_profile()),
        &mut c_bad,
        &mut t_bad,
    ))
    .unwrap_err();
    assert!(matches!(err, NexaError::PayloadInvalid { .. }));

    // 3. Normalized examinationHour ("8:5" -> "08:05", "08:30:15" -> "08:30:15"),
    //    otherImageValue orderNumber == 40 over STATIC_HEALTHCHECK_DETAILS (max 39 + 1),
    //    and partial detail province + Excel province & ward resolves Excel's province first!
    let mut row_full = minimal_valid_row("001090012345");
    row_full
        .values
        .insert("examinationDate".into(), json!("17/06/2026 09:05:12"));
    row_full
        .values
        .insert("otherImageValue".into(), json!("Siêu âm tuyến giáp"));
    row_full
        .values
        .insert("newCurrentProvinceId".into(), json!("Thành phố Hà Nội"));
    row_full
        .values
        .insert("newCurrentWardId".into(), json!("Phường Hoàn Kiếm"));
    row_full
        .values
        .insert("newResidentProvinceId".into(), json!("Thành phố Hải Phòng"));
    row_full
        .values
        .insert("newResidentWardId".into(), json!("Phường Hồng Bàng"));

    let mut t_full = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }), // healthcheck-details -> STATIC_HEALTHCHECK_DETAILS (H37=37, H38=38, H39=39)
        json!({ "data": [
            { "provinceId": "01", "nameVi": "Thành phố Hà Nội" },
            { "provinceId": "31", "nameVi": "Thành phố Hải Phòng" }
        ] }),
        json!({ "data": [{ "wardId": "00001", "nameVi": "Phường Hoàn Kiếm" }] }),
        json!({ "data": [{ "wardId": "11300", "nameVi": "Phường Hồng Bàng" }] }),
    ]);
    let mut c_full = CatalogCache::new();
    let built = block_on_ready(builder::build(
        &row_full,
        &mapping,
        Some(&existing),
        &[],
        None,
        Some(&test_profile()),
        &mut c_full,
        &mut t_full,
    ))
    .unwrap();

    assert_eq!(
        built.payload["medicalRecords"]["examinationDate"],
        json!("17/06/2026 09:05:12")
    );
    assert_eq!(
        built.payload["medicalRecords"]["examinationHour"],
        json!("09:05:12")
    );
    let imgs = built.payload["formKhamCanLamSang"]["serviceImages"]
        .as_array()
        .unwrap();
    assert_eq!(imgs.len(), 4);
    assert_eq!(imgs[3]["orderNumber"], json!(40));

    assert_eq!(
        built.payload["patientInfo"]["newCurrentProvinceId"],
        json!("01")
    );
    assert_eq!(
        built.payload["patientInfo"]["newCurrentWardId"],
        json!("00001")
    );
    assert_eq!(
        built.payload["patientInfo"]["newResidentProvinceId"],
        json!("31")
    );
    assert_eq!(
        built.payload["patientInfo"]["newResidentWardId"],
        json!("11300")
    );
    let ward_queries: Vec<Vec<(String, String)>> = t_full
        .calls
        .iter()
        .filter_map(|c| match c {
            RecordedCall::Get { path, query } if path == WARDS_NEW_PATH => Some(query.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ward_queries.len(), 2);
    assert!(
        ward_queries[0].contains(&("provinceId".to_string(), "01".to_string())),
        "current ward must query Excel province 01, not detail province 24"
    );
    assert!(
        ward_queries[1].contains(&("provinceId".to_string(), "31".to_string())),
        "resident ward must query Excel province 31, not detail province 24"
    );

    // Also test explicit "8:5" normalization -> "08:05"
    let mut m_short = mapping;
    m_short
        .defaults
        .medical_record_info
        .insert("examinationHour".to_string(), json!("8:5"));
    let row_plain = minimal_valid_row("001090012345");
    let built_short = block_on_ready(builder::build(
        &row_plain,
        &m_short,
        Some(&existing),
        &[],
        None,
        Some(&test_profile()),
        &mut c_full,
        &mut t_full,
    ))
    .unwrap();
    assert_eq!(
        built_short.payload["medicalRecords"]["examinationDate"],
        json!("17/06/2026 08:05:00")
    );
    assert_eq!(
        built_short.payload["medicalRecords"]["examinationHour"],
        json!("08:05")
    );
}

#[test]
fn schema_hints_labels_and_user_guide_reflect_official_template() {
    let layout = HEALTH_CHECKUP_SCHEMA.official_4row_layout().unwrap();
    let ngay_do = layout
        .columns
        .iter()
        .find(|c| c.header == "Ngày đo*")
        .unwrap();
    assert!(ngay_do.hint.contains("không gửi lên cổng"));
    for col in layout.columns {
        assert!(
            !col.hint.contains("  "),
            "double space in hint for {:?}: {:?}",
            col.header,
            col.hint
        );
        assert!(
            !col.hint.contains("thầm(Ví"),
            "missing space before paren in hint: {:?}",
            col.hint
        );
    }

    let find_field = |api_path: &str| {
        HEALTH_CHECKUP_FIELDS
            .iter()
            .find(|f| f.api_path == api_path)
            .unwrap()
    };
    assert_eq!(find_field("labH32").label_vi, "XN Bilirubin TP (H32)");
    assert_eq!(find_field("labH33").label_vi, "XN Protein TP (H33)");
    assert_eq!(find_field("labH34").label_vi, "XN Albumin (H34)");
    assert_eq!(find_field("labH35").label_vi, "XN CRP (H35)");
    assert_eq!(find_field("labH36").label_vi, "XN TSH (H36)");

    let vi_text: String = HealthCheckupModule
        .user_guide(Language::Vi)
        .iter()
        .map(|g| format!("{}\n{}", g.heading, g.body))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(vi_text.contains("107 cột"));
    assert!(vi_text.contains("4 hàng"));
    assert!(vi_text.contains("DM Mã đối tượng KSK"));
    assert!(vi_text.contains("Số CCCD/Mã định danh công dân*"));
    assert!(vi_text.contains("Cột DC"));
    assert!(!vi_text.contains("nền vàng"));

    let en_text: String = HealthCheckupModule
        .user_guide(Language::En)
        .iter()
        .map(|g| format!("{}\n{}", g.heading, g.body))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(en_text.contains("107-column"));
    assert!(en_text.contains("4-row"));
    assert!(en_text.contains("Column DC"));
    assert!(en_text.contains("offline") && en_text.contains("online"));
    assert!(!en_text.contains("yellow"));
}

#[test]
fn create_op_isolates_search_api_error_and_propagates_auth_expired() {
    let module = HealthCheckupModule;
    let mapping = default_mapping();
    let row = minimal_valid_row("001090012345");

    // 1. HTTP 500 on patient search -> RowStatus::Failed with MessageCode::RowSearchFailed
    let mut op_api_err = module
        .make_batch_op_with_profile(BatchMode::Create, mapping.clone(), Some(test_profile()))
        .unwrap();
    let mut t_api_err = MockTransport {
        replies: VecDeque::from([Err(NexaError::ApiError {
            message: "HTTP 500 internal error".to_string(),
            status: Some(500),
            body: None,
        })]),
        calls: Vec::new(),
    };
    let prep = block_on_ready(op_api_err.prepare_row(&row, &mut t_api_err)).unwrap();
    let early = prep
        .early_outcome
        .expect("HTTP 500 search error must return early RowStatus::Failed");
    assert_eq!(early.status, RowStatus::Failed);
    assert_eq!(early.msgs[0].code, MessageCode::RowSearchFailed);

    // 2. AuthExpired on patient search -> propagates Err(NexaError::AuthExpired(_))
    let mut op_auth_err = module
        .make_batch_op_with_profile(BatchMode::Create, mapping, Some(test_profile()))
        .unwrap();
    let mut t_auth_err = MockTransport {
        replies: VecDeque::from([Err(NexaError::AuthExpired("session expired".to_string()))]),
        calls: Vec::new(),
    };
    let err = block_on_ready(op_auth_err.prepare_row(&row, &mut t_auth_err)).unwrap_err();
    assert!(matches!(err, NexaError::AuthExpired(_)));
}

#[test]
fn unverified_patient_match_does_not_trigger_allow_create_patient() {
    let mut mapping = default_mapping();
    mapping.search.allow_create_patient = true;
    let row = minimal_valid_row("001");

    let mut op = HealthCheckupModule
        .make_batch_op_with_profile(BatchMode::Create, mapping, Some(test_profile()))
        .unwrap();
    let mut transport = MockTransport::with_json(vec![json!({
        "data": {
            "content": [{
                "patientId": 9999,
                "citizenIdentification": "999",
                "fullname": "Conflicting Patient"
            }]
        }
    })]);

    let prep = block_on_ready(op.prepare_row(&row, &mut transport)).unwrap();
    let early = prep
        .early_outcome
        .expect("conflicting singleton must fail early rather than creating a new patient");
    assert_eq!(early.status, RowStatus::Failed);
    assert_eq!(early.msgs[0].code, MessageCode::RowUnverifiedPatient);
    assert!(
        prep.artifacts
            .iter()
            .any(|(name, _)| name == "search_response_row_4.json")
    );
    assert_eq!(transport.calls.len(), 1);
}

#[test]
fn ensure_json_object_success_rejects_error_envelopes_and_non_objects() {
    // 1. sync_create_checkup rejects explicit error flags / bad codes as ApiError,
    //    and non-objects as UncertainOutcome.
    for err_payload in [
        json!({ "success": false, "message": "denied" }),
        json!({ "error": true, "message": "boom" }),
        json!({ "code": 500, "message": "server fail" }),
        json!({ "code": "400", "message": "bad request" }),
    ] {
        let mut t = MockTransport::with_json(vec![err_payload]);
        let err = block_on_ready(sync_create_checkup(&mut t, &json!({}))).unwrap_err();
        assert!(
            matches!(err, NexaError::ApiError { .. }),
            "expected ApiError, got {err:?}"
        );
    }

    for non_obj in [Value::Null, json!("<html>login</html>"), json!([1, 2])] {
        let mut t = MockTransport::with_json(vec![non_obj]);
        let err = block_on_ready(sync_create_checkup(&mut t, &json!({}))).unwrap_err();
        assert!(
            matches!(err, NexaError::UncertainOutcome { .. }),
            "expected UncertainOutcome, got {err:?}"
        );
    }

    for ok_payload in [
        json!({ "code": 0, "data": { "medicalRecordId": 11 } }),
        json!({ "code": "200", "medicalRecordId": 22 }),
        json!({ "status": "ok" }),
        json!({}),
    ] {
        let mut t = MockTransport::with_json(vec![ok_payload]);
        assert!(block_on_ready(sync_create_checkup(&mut t, &json!({}))).is_ok());
    }

    // 2. delete_checkup_record rejects error flags, bad codes, and non-objects as ApiError.
    for bad_del in [
        json!("<html>login</html>"),
        Value::Null,
        json!({ "success": false }),
        json!({ "code": 500 }),
    ] {
        let mut t = MockTransport::with_json(vec![bad_del]);
        let err = block_on_ready(delete_checkup_record(&mut t, &json!(123))).unwrap_err();
        assert!(
            matches!(err, NexaError::ApiError { .. }),
            "expected ApiError on delete, got {err:?}"
        );
    }
}

#[test]
fn create_op_live_mode_rejects_column_dc_when_account_profile_missing() {
    let mapping = default_mapping();
    let mut row = minimal_valid_row("079099000123");
    row.raw.insert(
        OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
        CellValue::String("99999".to_string()),
    );

    let mut op = HealthCheckupModule
        .make_batch_op_with_profile(BatchMode::Create, mapping, None)
        .unwrap();
    let mut transport = MockTransport::with_json(vec![]);
    let prep = block_on_ready(op.prepare_row(&row, &mut transport)).unwrap();
    let early = prep
        .early_outcome
        .expect("live prepare_row with profile=None and populated Column DC must fail early");
    assert_eq!(early.status, RowStatus::Invalid);
    assert!(transport.calls.is_empty());
}

#[test]
fn catalog_cache_pre_normalized_repeated_lookups_and_ambiguity_checks() {
    let mut t = MockTransport::with_json(vec![
        // 1. exam types (g3 takes precedence over non-g3 with same code/name)
        json!({ "data": [
            { "id": 10, "groupType": 1, "code": "KSK", "nameVi": "Khám sức khỏe" },
            { "id": 100, "groupType": 3, "code": "KSK", "nameVi": "Khám sức khỏe" },
            { "id": 15, "groupType": 3, "code": "KSKDK", "nameVi": "Khám sức khỏe định kỳ" }
        ] }),
        // 2. exam objects (with and without "KSK:" prefix)
        json!({ "data": [
            { "objectId": 98, "codeVi": "98", "nameVi": "KSK: Khám sức khỏe học sinh, sinh viên" },
            { "objectId": 104, "codeVi": "104", "nameVi": "Khám sức khỏe theo yêu cầu" }
        ] }),
        // 3. provinces (includes ambiguous stripped suffix "An Giang" vs "Tỉnh An Giang" and unique "Thành phố Hà Nội")
        json!({ "data": [
            { "provinceId": "01", "code": "01", "nameVi": "Thành phố Hà Nội" },
            { "provinceId": "89A", "code": "89A", "nameVi": "Tỉnh An Giang" },
            { "provinceId": "89B", "code": "89B", "nameVi": "Thành phố An Giang" }
        ] }),
        // 4. wards for province "01" (includes stripped prefixes + ambiguous pair)
        json!({ "data": [
            { "wardId": "00001", "code": "00001", "nameVi": "Phường Hoàn Kiếm" },
            { "wardId": "00002", "code": "00002", "nameVi": "Đặc khu Bạch Long Vĩ" },
            { "wardId": "00010", "code": "00010", "nameVi": "Xã Tân Lập" },
            { "wardId": "00011", "code": "00011", "nameVi": "Phường Tân Lập" }
        ] }),
        // 5. jobs (composite label + ambiguous split name)
        json!({ "data": [
            { "jobId": 40, "code": "04", "nameVi": "04 - Công nhân" },
            { "jobId": 50, "code": "05", "nameVi": "05 - Nông dân" },
            { "jobId": 51, "code": "51", "nameVi": "51 - Nông dân" }
        ] }),
    ]);

    let mut cache = CatalogCache::new();

    // Repeated exam type lookups hit network only once
    assert_eq!(
        block_on_ready(cache.resolve_exam_type(&mut t, &json!("ksk"))).unwrap(),
        100
    );
    assert_eq!(
        block_on_ready(cache.resolve_exam_type(
            &mut t,
            &json!("Kha\u{0301}m su\u{031B}\u{0301}c kho\u{0309}e đi\u{0323}nh ky\u{0300}")
        ))
        .unwrap(),
        15
    );
    assert_eq!(t.calls.len(), 1);

    // Repeated exam object lookups (with/without KSK prefix, code, objectId) hit network only once
    assert_eq!(
        block_on_ready(
            cache.resolve_exam_object(&mut t, &json!("Khám sức khỏe học sinh, sinh viên"))
        )
        .unwrap(),
        json!(98)
    );
    assert_eq!(
        block_on_ready(
            cache.resolve_exam_object(&mut t, &json!("KSK: Khám sức khỏe theo yêu cầu"))
        )
        .unwrap(),
        json!(104)
    );
    assert_eq!(
        block_on_ready(cache.resolve_exam_object(&mut t, &json!("98"))).unwrap(),
        json!(98)
    );
    assert_eq!(t.calls.len(), 2);

    // Province lookups: exact, stripped ("Hà Nội", "TP Hà Nội"), and ambiguous stripped match
    assert_eq!(
        block_on_ready(cache.resolve_province(&mut t, "Hà Nội", "province")).unwrap(),
        json!("01")
    );
    assert_eq!(
        block_on_ready(cache.resolve_province(&mut t, "TP. Hà Nội", "province")).unwrap(),
        json!("01")
    );
    assert_eq!(
        block_on_ready(cache.resolve_province(&mut t, "Tỉnh An Giang", "province")).unwrap(),
        json!("89A")
    );
    let ambig_prov =
        block_on_ready(cache.resolve_province(&mut t, "An Giang", "province")).unwrap_err();
    assert!(matches!(ambig_prov, NexaError::PayloadInvalid { .. }));
    assert!(ambig_prov.to_string().contains("ambiguous catalog match"));
    assert_eq!(t.calls.len(), 3);

    // Ward lookups: stripped prefixes ("Hoàn Kiếm", "Bạch Long Vĩ"), exact ("Xã Tân Lập"), ambiguous ("Tân Lập")
    assert_eq!(
        block_on_ready(cache.resolve_ward(&mut t, &json!("01"), "Hoàn Kiếm", "ward")).unwrap(),
        json!("00001")
    );
    assert_eq!(
        block_on_ready(cache.resolve_ward(&mut t, &json!("01"), "Bạch Long Vĩ", "ward")).unwrap(),
        json!("00002")
    );
    assert_eq!(
        block_on_ready(cache.resolve_ward(&mut t, &json!("01"), "Xã Tân Lập", "ward")).unwrap(),
        json!("00010")
    );
    let ambig_ward =
        block_on_ready(cache.resolve_ward(&mut t, &json!("01"), "Tân Lập", "ward")).unwrap_err();
    assert!(matches!(ambig_ward, NexaError::PayloadInvalid { .. }));
    assert!(ambig_ward.to_string().contains("ambiguous catalog match"));
    assert_eq!(t.calls.len(), 4);

    // Job lookups: exact composite, bare name against composite catalog entry, code match, ambiguous split name
    assert_eq!(
        block_on_ready(cache.resolve_job(&mut t, "04 - Công nhân")).unwrap(),
        json!(40)
    );
    assert_eq!(
        block_on_ready(cache.resolve_job(&mut t, "Công nhân")).unwrap(),
        json!(40)
    );
    assert_eq!(
        block_on_ready(cache.resolve_job(&mut t, "05")).unwrap(),
        json!(50)
    );
    let ambig_job = block_on_ready(cache.resolve_job(&mut t, "Nông dân")).unwrap_err();
    assert!(matches!(ambig_job, NexaError::PayloadInvalid { .. }));
    assert!(ambig_job.to_string().contains("ambiguous catalog match"));
    assert_eq!(t.calls.len(), 5);
}
