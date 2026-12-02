//! Comprehensive unit and integration tests for the `health-checkup` clinical module.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use tempfile::tempdir;

use hssk_jobs::mode::{ExecutionMode, LiveConfirmation};
use hssk_jobs::operation::{BatchMode, BatchOperation, CoercedRow};
use hssk_jobs::runner::{BatchRunner, Callbacks, RunOptions};
use hssk_platform::CancellationToken;
use hssk_platform::api::transport::ApiTransport;
use hssk_platform::auth::ProfileData;
use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;
use hssk_platform::events::{Language, MessageCode, RowStatus};
use hssk_platform::storage::{LedgerState, SqliteStore, StateStore};
use hssk_schema::excel::coerce::coerce_row;
use hssk_schema::excel::failed_rows::{FailedRowEntry, write_failed_rows};
use hssk_schema::excel::reader::{CellValue, RawRow, read_rows};
use hssk_schema::excel::template::{TemplateMode, make_template};
use hssk_schema::mapping::{MappingConfig, filter_delete_mapping, parse_mapping_for_schema};
use hssk_schema::schema::{RecordSchema, is_valid_target};

use hssk_modules::health_checkup::HealthCheckupModule;
use hssk_modules::health_checkup::api::{
    CREATE_PATH, CatalogCache, DELETE_4210_PATH, EXAM_OBJECT_PATH, HEALTHCHECK_DETAILS_PATH,
    ICD10_PATH, JOBS_PATH, PATIENT_DETAIL_PATH, PATIENT_INSURANCE_PATH, PROVINCES_NEW_PATH,
    SEARCH_PATH, TYPE_EXAM_PATH, WARDS_NEW_PATH,
};
use hssk_modules::health_checkup::builder::{
    self, parse_blood_abo, parse_blood_rh, parse_gender_id, parse_grade, vn_date_to_utc_iso,
};
use hssk_modules::health_checkup::ops::HealthCheckupDeleteOp;
use hssk_modules::health_checkup::schema::HEALTH_CHECKUP_SCHEMA;
use hssk_modules::traits::{ClinicalModule, NavGroup};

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
    replies: VecDeque<Result<Value, HsskError>>,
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
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, HsskError> {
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

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError> {
        self.calls.push(RecordedCall::PostJson {
            path: path.to_string(),
            body: body.clone(),
        });
        self.replies
            .pop_front()
            .unwrap_or_else(|| panic!("MockTransport ran out of replies on POST {path}"))
    }

    async fn put_json(&mut self, _path: &str, _body: &Value) -> Result<Value, HsskError> {
        unreachable!("health_checkup does not use PUT")
    }

    async fn delete_json(&mut self, _path: &str) -> Result<Value, HsskError> {
        unreachable!("health_checkup does not use DELETE")
    }

    async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, HsskError> {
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
    assert_eq!(mapping.identifier.column, "Số CCCD / Mã định danh");
    assert_eq!(mapping.header_row, 1);

    // Every labH01..labH39 and all 15 *Doctor fields must be registered in schema
    for n in 1..=39 {
        let code = format!("labH{n:02}");
        assert!(
            is_valid_target(&HEALTH_CHECKUP_SCHEMA, &code),
            "missing schema target {code}"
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
        Err(HsskError::Config(_))
    ));
    assert!(matches!(
        module.make_batch_op(BatchMode::Delete, mapping),
        Err(HsskError::Config(_))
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
        Err(HsskError::Config(_))
    ));
    let delete_op = module
        .make_batch_op(BatchMode::Delete, delete_merged)
        .expect("Delete mode must succeed with overlay mapping");
    assert_eq!(delete_op.module_id(), "health-checkup");
    assert_eq!(delete_op.mode(), BatchMode::Delete);
    assert!(!delete_op.uses_ledger());
}

#[test]
fn template_three_row_and_failed_rows_one_row_round_trip_cleanly() {
    let dir = tempdir().unwrap();
    let mapping = default_mapping();
    let tpl_path = dir.path().join("hc_template.xlsx");

    make_template(
        &HEALTH_CHECKUP_SCHEMA,
        &mapping,
        TemplateMode::Create,
        &tpl_path,
        true,
        false,
    )
    .unwrap();

    // Read back 3-row template: zero warnings, zero coercion errors/warnings on example rows
    let mut warnings = Vec::new();
    let rows = read_rows(&tpl_path, &mapping, Some(|m| warnings.push(m))).unwrap();
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].row_index, 4);

    let row2_headers = &rows[0].headers;
    assert_eq!(row2_headers[0], "STT");
    assert_eq!(row2_headers[1], "Số CCCD / Mã định danh");
    assert_eq!(
        row2_headers
            .iter()
            .filter(|h| h.as_str() == "Họ và tên")
            .count(),
        1
    );
    assert!(!row2_headers.iter().any(|h| h == "Ngày tháng năm sinh"));
    assert!(row2_headers.iter().any(|h| h == "Ngày sinh"));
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
    }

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
        re_read[0].cell_str("Số CCCD / Mã định danh"),
        rows[0].cell_str("Số CCCD / Mã định danh")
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
        "Số CCCD / Mã định danh".into(),
        CellValue::String("001090012345".into()),
    );
    cells.insert(
        "Họ và tên".into(),
        CellValue::String("Nguyễn Văn An".into()),
    );
    cells.insert("Ngày khám".into(), CellValue::String("17/06/2026".into()));
    cells.insert("Chiều cao".into(), CellValue::Float(0.0));
    cells.insert("Cân nặng".into(), CellValue::Float(0.0));
    cells.insert("Mã bệnh ICD-10".into(), CellValue::String("Z00.0".into()));
    cells.insert("Phân loại sức khỏe".into(), CellValue::String("1".into()));
    cells.insert(
        "Bác sĩ kết luận".into(),
        CellValue::String("BS. Hoa".into()),
    );
    cells.insert(
        "Ngày kết thúc khám".into(),
        CellValue::String("17/06/2026".into()),
    );
    let raw = RawRow::new(4, mapping.columns.keys().cloned().collect(), cells);
    let coerced = coerce_row(&raw, &mapping, &HEALTH_CHECKUP_SCHEMA);
    assert!(coerced.ok(), "errors: {:?}", coerced.errors);
    assert!(coerced.warnings.len() >= 2);
    assert!(!coerced.values.contains_key("bmi"));

    let mut transport = MockTransport::with_json(vec![
        json!({ "data": [{ "id": 15, "groupType": 3, "nameVi": "Khám sức khỏe định kỳ" }] }),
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
        json!({ "data": [{ "id": 15, "groupType": 3, "nameVi": "Khám sức khỏe định kỳ" }] }),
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

    // 9 top-level keys
    assert_eq!(dto.as_object().unwrap().len(), 9);
    assert_eq!(dto["medicalRecordId"], Value::Null);
    assert_eq!(dto["formDonThuoc"], json!([]));
    assert_eq!(
        dto["medicalRecords"]["examinationDate"],
        json!("17/06/2026 08:00:00")
    );
    assert_eq!(dto["medicalRecords"]["examinationHour"], json!("08:00"));
    assert_eq!(dto["medicalRecords"]["reasonCode"], json!(42));
    assert_eq!(dto["medicalRecords"]["physicalType"], json!(1));
    assert_eq!(dto["medicalRecords"]["heartType"], json!(2));
    assert_eq!(dto["medicalRecords"]["bloodAbo"], json!("3"));
    assert_eq!(dto["medicalRecords"]["bloodRh"], json!(1));
    assert_eq!(dto["medicalRecords"]["healthType"], json!(1));
    assert_eq!(dto["medicalRecords"]["isOccupationalDisease"], json!(false));
    assert_eq!(dto["medicalRecords"]["occupationalRiskId"], Value::Null);
    assert_eq!(dto["medicalPatientDetails"]["bmi"], json!("22.49"));

    // Body parts: 15 normal + hamTren (upperJawDesc="Tốt") = 16 (hamDuoi omitted)
    let parts = dto["medicalRecordsBodyParts"].as_array().unwrap();
    assert_eq!(parts.len(), 16);
    let eye = parts
        .iter()
        .find(|p| p["bodyPartName"] == "khamcoQuan.Mat")
        .expect("capital M khamcoQuan.Mat");
    assert_eq!(eye["description"], json!("Cận nhẹ 1.0D"));
    assert_eq!(eye["recordingUser"], json!("BS. Mắt"));
    assert!(
        parts
            .iter()
            .any(|p| p["bodyPartName"] == "khamcoQuan.hamTren")
    );
    assert!(
        !parts
            .iter()
            .any(|p| p["bodyPartName"] == "khamcoQuan.hamDuoi")
    );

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

    // Without examinationHour -> dd-MM-yyyy
    let mut mapping_no_hr = mapping;
    mapping_no_hr
        .defaults
        .medical_record_info
        .remove("examinationHour");
    let built_no_hr = block_on_ready(builder::build(
        &row,
        &mapping_no_hr,
        Some(&existing_patient),
        &insurance,
        None,
        Some(&test_profile()),
        &mut catalogs,
        &mut transport,
    ))
    .unwrap();
    assert_eq!(
        built_no_hr.payload["medicalRecords"]["examinationDate"],
        json!("17-06-2026")
    );
    assert_eq!(
        built_no_hr.payload["medicalRecords"]["examinationHour"],
        Value::Null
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
        json!({ "data": [{ "id": 15, "groupType": 3, "nameVi": "Khám sức khỏe" }] }),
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
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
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
        read_rows::<fn(hssk_platform::events::Msg)>(&input_path, &mapping, None).unwrap();
    let key1 = raw_rows[0].dedup_key(&mapping);
    let key2 = raw_rows[1].dedup_key(&mapping);

    // Pre-mark medical-history ledger for key1 -> MUST NOT skip health-checkup!
    store
        .mark_done("medical-history", &key1, Some("1"), Some("888"), 100.0)
        .unwrap();

    // 1. Dry-run (Limit = 1): writes 9-key payload JSON, does NOT POST create
    let mut dry_op = module
        .make_batch_op_with_profile(BatchMode::Create, mapping.clone(), Some(test_profile()))
        .unwrap();
    let mut dry_transport = MockTransport::with_json(vec![
        json!({ "content": [{ "patientId": 101, "identification": "001090012345", "fullname": "Nguyễn Văn An" }] }),
        json!({ "data": {
            "patientId": 101,
            "identification": "001090012345",
            "fullname": "Nguyễn Văn An",
            "newCurrentProvinceId": 1,
            "newCurrentWardId": 10,
            "newProvinceId": 1,
            "newWardId": 10,
            "jobId": 7
        } }),
        json!({ "data": [] }), // insurance
        json!({ "data": [{ "id": 15, "groupType": 3 }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }), // healthcheck-details
    ]);
    let dry_opts = RunOptions {
        input_path: input_path.clone(),
        mapping: mapping.clone(),
        mode: ExecutionMode::DryRun,
        limit: Some(1),
        settings: settings.clone(),
        retry_pending: false,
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
    assert!(dry_out.run_dir.join("payloads/row_4.json").is_file());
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
            "newCurrentProvinceId": 1,
            "newCurrentWardId": 10,
            "newProvinceId": 1,
            "newWardId": 10,
            "jobId": 7
        } }),
        json!({ "data": [] }),
        json!({ "data": [{ "id": 15, "groupType": 3 }] }),
        json!({ "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }] }),
        json!({ "data": [] }),
        // Row 1 multipart create -> success
        json!({ "code": 200, "data": { "medicalRecordId": 77701 } }),
        // Row 2 prepare (CatalogCache already holds typeExam, icd10 Z00.0, and healthcheck-details!)
        json!({ "content": [{ "patientId": 102, "identification": "001188054321", "fullname": "Trần Thị Bình" }] }),
        json!({ "data": {
            "patientId": 102,
            "identification": "001188054321",
            "fullname": "Trần Thị Bình",
            "newCurrentProvinceId": 1,
            "newCurrentWardId": 11,
            "newProvinceId": 1,
            "newWardId": 11,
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
        retry_pending: false,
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
    assert_eq!(
        store.get_state("health-checkup", &key1).unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store
            .lookup_record_id("health-checkup", &key1)
            .unwrap()
            .as_deref(),
        Some("77701")
    );
    // Code 10000 failure MUST NOT mark ledger done!
    assert_eq!(
        store.get_state("health-checkup", &key2).unwrap(),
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
        vec!["Số CCCD / Mã định danh".to_string(), "Mã hồ sơ".to_string()]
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
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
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
        cells.insert("Số CCCD / Mã định danh".to_string(), cccd.to_string());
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
        retry_pending: false,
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
        retry_pending: false,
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
        store.get_state("health-checkup", "001090012345|").unwrap(),
        None
    );
}
