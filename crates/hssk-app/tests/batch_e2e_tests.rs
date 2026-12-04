//! End-to-end wiremock Create / Update / Delete `BatchService` integration tests
//! (migrated from `crates/hssk-core/tests/pipeline_and_ops_tests.rs` plus SQLite WAL
//! `runs` history and `failed_rows.xlsx` coverage).

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use calamine::{Data, Reader, open_workbook_auto};
use serde_json::{Value, json};
use tempfile::tempdir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};
use zeroize::Zeroizing;

use hssk_app::{
    BatchMode, BatchRunRequest, BatchService, Callbacks, ExecutionMode, FAILED_ROWS_FILENAME,
    HealthCheckupModule, HistoryService, LiveConfirmation, MappingProfileService,
    MedicalHistoryModule, ModuleRegistry, OFFICIAL_FACILITY_COLUMN_HEADER, TemplateMode,
};
const TEST_MODULE_ID: &str = "medical-history";
use hssk_modules::medical_history::api::{
    CREATE_PATH, DELETE_PATH, DETAIL_PATH, SEARCH_PATH, UPDATE_PATH,
};
use hssk_platform::CancellationToken;
use hssk_platform::auth::{ProfileData, save_profile};
use hssk_platform::config::Settings;
use hssk_platform::events::{LogEvent, LogLevel, MessageCode, RowStatus};
use hssk_platform::storage::{LedgerState, RunFilter, SqliteStore, StateStore};

struct SeqResponder(Arc<Mutex<Vec<ResponseTemplate>>>);

impl Respond for SeqResponder {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let mut q = self.0.lock().unwrap();
        if q.len() > 1 {
            q.remove(0)
        } else {
            q[0].clone()
        }
    }
}

fn make_settings(base_url: &str, tmp: &Path) -> Settings {
    let mut s = Settings::with_dirs(tmp.join("data"), tmp.join("cfg"));
    s.base_url = base_url.to_string();
    s.request_delay = 0.0;
    s.jitter = 0.0;
    s.max_retries = 2;
    s.backoff_base = 0.0;
    s.backoff_cap = 0.0;
    s.circuit_breaker_threshold = 3;
    s.connect_timeout = 2.0;
    s.read_timeout = 2.0;
    s
}

fn make_batch_service(settings: Settings, store: Arc<dyn StateStore>) -> BatchService {
    let mut registry = ModuleRegistry::new();
    registry.register(Arc::new(MedicalHistoryModule));
    let mapping_svc = MappingProfileService::new(settings.clone()).with_workspace_config_dir(None);
    BatchService::with_store(settings, registry, store).with_mapping_service(mapping_svc)
}

fn write_create_xlsx(path: &Path, rows: &[(&str, &str)]) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let headers = [
        "Mã định danh",
        "Ngày khám",
        "Giờ kết thúc",
        "Mã hình thức khám",
        "Mã đối tượng khám",
        "Lý do khám",
        "Bệnh sử",
        "Da niêm mạc",
        "Toàn thân khác",
        "Tim mạch",
        "Hô hấp",
        "Tiêu hoá",
        "Thận, tiết niệu",
        "Tâm thần - Thần kinh",
        "Cơ xương khớp",
        "Nội tiết",
        "Bệnh máu",
        "Ngoại khoa",
        "Sản phụ khoa",
        "Tai mũi họng",
        "Răng hàm mặt",
        "Mắt",
        "Da liễu",
        "Dinh dưỡng",
        "Vận động",
        "Đánh giá phát triển thể chất",
        "Cơ quan khác",
        "Chẩn đoán",
        "Bệnh kèm theo",
        "Bệnh theo dõi",
        "Tư vấn điều trị",
        "Mã kết quả khám",
        "Mã tình trạng ra viện",
        "Bác sĩ",
        "Mạch",
        "Nhiệt độ",
        "HA tối đa",
        "HA tối thiểu",
        "Nhịp thở",
        "Cân nặng",
        "Chiều cao",
        "BMI",
        "Vòng bụng",
        "Vòng ngực",
        "Mắt trái (kính)",
        "Mắt trái (không kính)",
        "Mắt phải (kính)",
        "Mắt phải (không kính)",
    ];
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    for (idx, (id, exam_date)) in rows.iter().enumerate() {
        let r = (idx + 1) as u32;
        if !id.is_empty() {
            ws.write_string(r, 0, *id).unwrap();
        }
        ws.write_string(r, 1, *exam_date).unwrap();
        ws.write_string(r, 2, *exam_date).unwrap();
        ws.write_number(r, 3, 100.0).unwrap();
        ws.write_number(r, 4, 93.0).unwrap();
        ws.write_string(r, 27, "0000 - Bình thường").unwrap();
        ws.write_number(r, 31, 3.0).unwrap();
        ws.write_number(r, 32, 1.0).unwrap();
        ws.write_string(r, 33, "Nguyễn Thị Hoa").unwrap();
        ws.write_number(r, 34, 80.0).unwrap();
        ws.write_number(r, 35, 36.8).unwrap();
        ws.write_number(r, 39, 55.0).unwrap();
        ws.write_number(r, 40, 165.0).unwrap();
    }
    wb.save(path).unwrap();
}

fn write_update_xlsx(path: &Path, id: &str, record_id: i64, pulse: i64) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let headers = [
        "Mã định danh",
        "Ngày khám",
        "Giờ kết thúc",
        "Mã hình thức khám",
        "Mã đối tượng khám",
        "Lý do khám",
        "Bệnh sử",
        "Da niêm mạc",
        "Toàn thân khác",
        "Tim mạch",
        "Hô hấp",
        "Tiêu hoá",
        "Thận, tiết niệu",
        "Tâm thần - Thần kinh",
        "Cơ xương khớp",
        "Nội tiết",
        "Bệnh máu",
        "Ngoại khoa",
        "Sản phụ khoa",
        "Tai mũi họng",
        "Răng hàm mặt",
        "Mắt",
        "Da liễu",
        "Dinh dưỡng",
        "Vận động",
        "Đánh giá phát triển thể chất",
        "Cơ quan khác",
        "Chẩn đoán",
        "Bệnh kèm theo",
        "Bệnh theo dõi",
        "Tư vấn điều trị",
        "Mã kết quả khám",
        "Mã tình trạng ra viện",
        "Bác sĩ",
        "Mạch",
        "Nhiệt độ",
        "HA tối đa",
        "HA tối thiểu",
        "Nhịp thở",
        "Cân nặng",
        "Chiều cao",
        "BMI",
        "Vòng bụng",
        "Vòng ngực",
        "Mắt trái (kính)",
        "Mắt trái (không kính)",
        "Mắt phải (kính)",
        "Mắt phải (không kính)",
        "Mã hồ sơ",
    ];
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    ws.write_string(1, 0, id).unwrap();
    ws.write_string(1, 1, "17/06/2026").unwrap();
    ws.write_string(1, 2, "17/06/2026").unwrap();
    ws.write_number(1, 3, 100.0).unwrap();
    ws.write_number(1, 4, 93.0).unwrap();
    ws.write_string(1, 27, "0000 - Bình thường").unwrap();
    ws.write_number(1, 31, 3.0).unwrap();
    ws.write_number(1, 32, 1.0).unwrap();
    ws.write_string(1, 33, "Nguyễn Thị Hoa").unwrap();
    ws.write_number(1, 34, pulse as f64).unwrap();
    ws.write_number(1, 35, 37.0).unwrap();
    ws.write_number(1, 48, record_id as f64).unwrap();
    wb.save(path).unwrap();
}

fn write_delete_xlsx(path: &Path, rows: &[(&str, Option<i64>)]) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.write_string(0, 0, "Mã định danh").unwrap();
    ws.write_string(0, 1, "Mã hồ sơ").unwrap();
    for (idx, (id, rid)) in rows.iter().enumerate() {
        let r = (idx + 1) as u32;
        ws.write_string(r, 0, *id).unwrap();
        if let Some(val) = rid {
            ws.write_number(r, 1, *val as f64).unwrap();
        }
    }
    wb.save(path).unwrap();
}

fn base_req(
    batch_mode: BatchMode,
    input_path: &Path,
    execution_mode: ExecutionMode,
) -> BatchRunRequest {
    BatchRunRequest {
        module_id: TEST_MODULE_ID.to_string(),
        batch_mode,
        input_path: input_path.to_path_buf(),
        explicit_mapping: None,
        execution_mode,
        limit: None,
        delay_override: None,
        retry_pending: false,
        reset_ledger: false,
        token: Some(Zeroizing::new("tok-test".to_string())),
        token_exp_unix: None,
        profile: None,
        cancel: CancellationToken::new(),
    }
}

#[tokio::test]
async fn batch_service_create_dry_run_pending_recovery_failed_rows_and_history() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());

    save_profile(
        &settings,
        &ProfileData {
            display_name: "Trạm Y tế".into(),
            username: "yt_27084_u".into(),
            healthfacilities_id: Some("27084".into()),
            captured_at: 0.0,
            ..Default::default()
        },
    )
    .unwrap();

    let xlsx = dir.path().join("create.xlsx");
    write_create_xlsx(&xlsx, &[("2700020596A", "17/06/2026"), ("", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 372954970, "medicalIdentifierCode": "2700020596A", "fullname": "Nguyễn Văn An"}]}
        })))
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings.clone(), store.clone());

    // 1. Dry-run: writes payload & search dump + failed_rows.xlsx for invalid row 3, zero create calls, zero ledger
    let dry = svc
        .run_batch(
            base_req(BatchMode::Create, &xlsx, ExecutionMode::DryRun),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.summary.count(RowStatus::DryRunOk), 1);
    assert_eq!(dry.summary.count(RowStatus::Invalid), 1);
    assert!(dry.run_dir.join("first_search_response.json").exists());
    assert!(dry.run_dir.join("payloads/row_2.json").exists());
    assert!(dry.has_results_xlsx);
    assert!(dry.has_failed_rows_xlsx);
    assert!(dry.run_dir.join(FAILED_ROWS_FILENAME).exists());
    assert!(!store.has_pending(TEST_MODULE_ID).unwrap());
    assert_eq!(
        store
            .get_state(TEST_MODULE_ID, "2700020596A|17/06/2026")
            .unwrap(),
        None
    );

    // 2. Live run 1: create returns 400 -> Failed + pending marker written in SQLite
    let seq = SeqResponder(Arc::new(Mutex::new(vec![
        ResponseTemplate::new(400).set_body_json(json!({"message": "simulated interrupted send"})),
        ResponseTemplate::new(200).set_body_json(json!({"data": {"medicalRecordId": 555}})),
    ])));
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(seq)
        .expect(2) // 1 in live run 1, 0 in live run 2, 1 in live run 3, 0 in live run 4
        .mount(&server)
        .await;

    let live1 = svc
        .run_batch(
            base_req(
                BatchMode::Create,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert!(!live1.dry_run);
    assert_eq!(live1.summary.count(RowStatus::Failed), 1);
    assert_eq!(live1.summary.count(RowStatus::Invalid), 1);
    assert!(live1.has_failed_rows_xlsx);
    assert!(svc.has_pending_ledger(TEST_MODULE_ID).unwrap());
    assert_eq!(
        store
            .get_state(TEST_MODULE_ID, "2700020596A|17/06/2026")
            .unwrap(),
        Some(LedgerState::Pending)
    );

    // 3. Live run 2 without retry_pending -> PendingVerify, zero create calls
    let live2 = svc
        .run_batch(
            base_req(
                BatchMode::Create,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_gui_modal_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(live2.summary.count(RowStatus::PendingVerify), 1);
    assert_eq!(live2.summary.created(), 0);

    // 4. Live run 3 with retry_pending=true -> resends, succeeds, upgrades ledger to Done with recordId=555
    let mut req3 = base_req(
        BatchMode::Create,
        &xlsx,
        ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
    );
    req3.retry_pending = true;
    let live3 = svc.run_batch(req3, Callbacks::default()).await.unwrap();
    assert_eq!(live3.summary.created(), 1);
    assert!(!svc.has_pending_ledger(TEST_MODULE_ID).unwrap());
    assert_eq!(
        store
            .lookup_record_id(TEST_MODULE_ID, "2700020596A|17/06/2026")
            .unwrap()
            .as_deref(),
        Some("555")
    );

    // 5. Live run 4 -> SkippedAlready with recordId=555
    let live4 = svc
        .run_batch(
            base_req(
                BatchMode::Create,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(live4.summary.count(RowStatus::SkippedAlready), 1);
    assert_eq!(live4.summary.created(), 0);
    assert_eq!(live4.results[0].record_id, Some(json!(555)));

    // 6. Verify runs recorded in SQLite history
    let history = HistoryService::new(store.clone());
    let all_runs = history.list_runs(&RunFilter::default()).unwrap();
    assert_eq!(all_runs.len(), 5);
    let live_runs = history
        .list_runs(&RunFilter {
            module_id: Some(TEST_MODULE_ID.to_string()),
            kind: Some("create".to_string()),
            dry_run: Some(false),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(live_runs.len(), 4);

    // 7. Reset module ledger clears entries
    svc.reset_module_ledger(TEST_MODULE_ID).unwrap();
    assert_eq!(
        store
            .get_state(TEST_MODULE_ID, "2700020596A|17/06/2026")
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn batch_service_missing_facility_id_and_drift_dedup_and_search_dumps() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, store);

    // 1. Missing healthfacilitiesId (no profile, no default) -> per-row Invalid, zero create calls
    let xlsx_one = dir.path().join("one.xlsx");
    write_create_xlsx(&xlsx_one, &[("2700020596A", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "medicalIdentifierCode": "2700020596A"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(0)
        .mount(&server)
        .await;

    let missing_fac = svc
        .run_batch(
            base_req(
                BatchMode::Create,
                &xlsx_one,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(missing_fac.summary.count(RowStatus::Invalid), 1);
    assert_eq!(
        missing_fac.results[0].msgs[0].code,
        MessageCode::RowPayloadInvalid
    );
    assert!(
        missing_fac.results[0]
            .message()
            .contains("healthfacilitiesId")
    );

    // 2. Drifted search shape across 2 rows -> emits exactly 1 LogDrift + dumps search_response_row_2/3.json
    server.reset().await;
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"unexpected": "shape"})))
        .expect(2)
        .mount(&server)
        .await;

    let xlsx_two = dir.path().join("two.xlsx");
    write_create_xlsx(
        &xlsx_two,
        &[("2700020596A", "17/06/2026"), ("2700020597B", "17/06/2026")],
    );
    let logs: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();
    let drifted = svc
        .run_batch(
            base_req(BatchMode::Create, &xlsx_two, ExecutionMode::DryRun),
            Callbacks {
                on_log: Arc::new(move |ev| logs_cb.lock().unwrap().push(ev)),
                ..Callbacks::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(drifted.summary.count(RowStatus::NoPatient), 2);
    assert!(drifted.run_dir.join("search_response_row_2.json").exists());
    assert!(drifted.run_dir.join("search_response_row_3.json").exists());
    assert!(drifted.has_failed_rows_xlsx);
    let drift_logs: Vec<LogEvent> = logs
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.code == Some(MessageCode::LogDrift))
        .cloned()
        .collect();
    assert_eq!(drift_logs.len(), 1);
    assert_eq!(drift_logs[0].level, LogLevel::Warning);
}

#[tokio::test]
async fn batch_service_update_fallback_facility_and_ledger_free() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, store.clone());

    let xlsx = dir.path().join("upd.xlsx");
    write_update_xlsx(&xlsx, "2700020596A", 388261169, 75);

    Mock::given(method("GET"))
        .and(path(format!("{DETAIL_PATH}/388261169")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "medicalRecordInfo": {
                "medicalRecordId": 388261169,
                "patientId": 372954970,
                "medicalIdentifierCode": "2700020596A",
                "healthfacilitiesId": "88888",
                "doctorName": "Nguyễn Thị Hoa"
            }
        })))
        .expect(2)
        .mount(&server)
        .await;

    let captured: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    Mock::given(method("POST"))
        .and(path(UPDATE_PATH))
        .respond_with(move |req: &Request| {
            let v: Value = serde_json::from_slice(&req.body).unwrap();
            cap_clone.lock().unwrap().push(v);
            ResponseTemplate::new(200).set_body_json(json!({}))
        })
        .expect(2)
        .mount(&server)
        .await;

    let u1 = svc
        .run_batch(
            base_req(
                BatchMode::Update,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(u1.summary.updated(), 1);
    assert_eq!(u1.results[0].record_id, Some(json!(388261169)));
    assert!(!u1.has_failed_rows_xlsx);
    assert_eq!(
        store
            .get_state(TEST_MODULE_ID, "2700020596A|17/06/2026")
            .unwrap(),
        None
    );

    // Second update runs again (ledger-free!)
    let u2 = svc
        .run_batch(
            base_req(
                BatchMode::Update,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_gui_modal_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(u2.summary.updated(), 1);

    let sent = captured.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0]["medicalRecordInfo"]["healthfacilitiesId"],
        json!("88888")
    );
    assert_eq!(
        sent[0]["medicalRecordInfo"]["medicalRecordId"],
        json!(388261169)
    );
    assert_eq!(sent[0]["medicalPatientDetailInfo"]["pulse"], json!(75));
    assert_eq!(sent[0]["deletedServiceIds"], json!([]));
    assert_eq!(sent[0]["deletedDrugIds"], json!([]));

    let upd_runs = HistoryService::new(store)
        .list_runs(&RunFilter {
            kind: Some("update".to_string()),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(upd_runs.len(), 2);
}

#[tokio::test]
async fn batch_service_delete_dry_run_and_exact_zero_byte_post() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, store.clone());

    let xlsx = dir.path().join("del.xlsx");
    write_delete_xlsx(&xlsx, &[("2700020596A", Some(388261169))]);

    Mock::given(method("GET"))
        .and(path(format!("{DETAIL_PATH}/388261169")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "medicalRecordInfo": {
                "patientId": 372954970,
                "medicalIdentifierCode": "2700020596A",
                "doctorName": "BS Test"
            }
        })))
        .mount(&server)
        .await;

    type CapturedDeleteReq = (Vec<u8>, Option<String>);
    let captured_reqs: Arc<Mutex<Vec<CapturedDeleteReq>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured_reqs.clone();

    Mock::given(method("POST"))
        .and(path(format!("{DELETE_PATH}/388261169")))
        .respond_with(move |req: &Request| {
            let cl = req
                .headers
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            cap_clone.lock().unwrap().push((req.body.clone(), cl));
            ResponseTemplate::new(200).set_body_json(json!({}))
        })
        .expect(1)
        .mount(&server)
        .await;

    // 1. Dry-run writes marker and sends 0 delete POSTs
    let dry = svc
        .run_batch(
            base_req(BatchMode::Delete, &xlsx, ExecutionMode::DryRun),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(dry.summary.count(RowStatus::DryRunOk), 1);
    let marker: Value =
        serde_json::from_str(&fs::read_to_string(dry.run_dir.join("payloads/row_2.json")).unwrap())
            .unwrap();
    assert_eq!(marker["action"], json!("delete"));
    assert_eq!(marker["medicalRecordId"], json!(388261169));

    // 2. Live sends exact empty body POST (Content-Length: 0)
    let live = svc
        .run_batch(
            base_req(
                BatchMode::Delete,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(live.summary.deleted(), 1);
    assert_eq!(live.results[0].record_id, Some(json!(388261169)));
    assert_eq!(live.results[0].patient_id, Some(json!(372954970)));

    let reqs = captured_reqs.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].0.is_empty(), "delete body must be 0 bytes");
    assert_eq!(reqs[0].1.as_deref(), Some("0"));

    let del_runs = HistoryService::new(store)
        .list_runs(&RunFilter {
            kind: Some("delete".to_string()),
            dry_run: Some(false),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(del_runs.len(), 1);
}

#[tokio::test]
async fn batch_service_cancellation_during_backoff_writes_partial_report_and_releases_lock() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let mut settings = make_settings(&server.uri(), dir.path());
    settings.backoff_base = 30.0;
    settings.backoff_cap = 30.0;
    settings.max_retries = 2;

    save_profile(
        &settings,
        &ProfileData {
            display_name: "Clin".into(),
            username: "u_27084_x".into(),
            healthfacilities_id: Some("27084".into()),
            captured_at: 0.0,
            ..Default::default()
        },
    )
    .unwrap();

    let xlsx = dir.path().join("cancel.xlsx");
    write_create_xlsx(&xlsx, &[("2700020596A", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "medicalIdentifierCode": "2700020596A"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(ResponseTemplate::new(503).insert_header("Retry-After", "30"))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings.clone(), store.clone());

    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_bg.cancel();
    });

    let mut req = base_req(
        BatchMode::Create,
        &xlsx,
        ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
    );
    req.cancel = cancel;

    let t0 = Instant::now();
    let outcome = svc.run_batch(req, Callbacks::default()).await.unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2));
    assert!(outcome.summary.aborted);
    assert!(outcome.run_dir.join("results.csv").exists());
    assert!(outcome.run_dir.join("events.jsonl").exists());
    assert!(outcome.run_dir.join("results.xlsx").exists());
    assert!(svc.has_pending_ledger(TEST_MODULE_ID).unwrap());

    // Lock was released cleanly!
    let _lock = hssk_app::RunLock::acquire_for_settings(&settings).unwrap();

    let runs = HistoryService::new(store)
        .list_runs(&RunFilter::default())
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert!(runs[0].aborted);
}

#[tokio::test]
async fn batch_service_edge_cases_empty_search_no_record_id_update_missing_facility_and_delete_404()
{
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings.clone(), store.clone());

    // 1. Legitimate empty search emits 0 drift logs, saves search_response_row_2.json, respects limit=1
    let xlsx_two = dir.path().join("two.xlsx");
    write_create_xlsx(
        &xlsx_two,
        &[("2700020596A", "17/06/2026"), ("2700020597B", "17/06/2026")],
    );
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"content": []}})))
        .expect(1)
        .mount(&server)
        .await;

    let logs: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();
    let mut req1 = base_req(BatchMode::Create, &xlsx_two, ExecutionMode::DryRun);
    req1.limit = Some(1);
    let res_empty = svc
        .run_batch(
            req1,
            Callbacks {
                on_log: Arc::new(move |ev| logs_cb.lock().unwrap().push(ev)),
                ..Callbacks::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(res_empty.summary.total, 1);
    assert_eq!(res_empty.summary.count(RowStatus::NoPatient), 1);
    assert!(
        res_empty
            .run_dir
            .join("search_response_row_2.json")
            .exists()
    );
    assert!(
        !logs
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.code == Some(MessageCode::LogDrift))
    );

    // 2. Create returning {} emits LogNoRecordId and "(no record id returned)" suffix
    server.reset().await;
    save_profile(
        &settings,
        &ProfileData {
            display_name: "Clin".into(),
            username: "u_27084_x".into(),
            healthfacilities_id: Some("27084".into()),
            captured_at: 0.0,
            ..Default::default()
        },
    )
    .unwrap();
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "medicalIdentifierCode": "2700020596A", "fullname": "An"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;

    let logs2: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs2_cb = logs2.clone();
    let mut req2 = base_req(
        BatchMode::Create,
        &xlsx_two,
        ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
    );
    req2.limit = Some(1);
    let no_rid = svc
        .run_batch(
            req2,
            Callbacks {
                on_log: Arc::new(move |ev| logs2_cb.lock().unwrap().push(ev)),
                ..Callbacks::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(no_rid.summary.created(), 1);
    assert!(no_rid.results[0].record_id.is_none());
    assert!(
        no_rid.results[0]
            .message()
            .ends_with(" (no record id returned)")
    );
    assert!(
        logs2
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.code == Some(MessageCode::LogNoRecordId))
    );

    // 3. Update without facility ID anywhere -> Invalid (RowPayloadInvalid), zero update POSTs
    let dir2 = tempdir().unwrap();
    let s2 = make_settings(&server.uri(), dir2.path());
    let svc2 = make_batch_service(s2, Arc::new(SqliteStore::open_in_memory().unwrap()));
    server.reset().await;
    let upd_xlsx = dir2.path().join("upd.xlsx");
    write_update_xlsx(&upd_xlsx, "2700020596A", 388261169, 75);

    Mock::given(method("GET"))
        .and(path(format!("{DETAIL_PATH}/388261169")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "medicalRecordInfo": {
                "medicalRecordId": 388261169,
                "patientId": 372954970,
                "medicalIdentifierCode": "2700020596A"
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(UPDATE_PATH))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let upd_invalid = svc2
        .run_batch(
            base_req(
                BatchMode::Update,
                &upd_xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert_eq!(upd_invalid.summary.count(RowStatus::Invalid), 1);
    assert_eq!(
        upd_invalid.results[0].msgs[0].code,
        MessageCode::RowPayloadInvalid
    );

    // 4. Delete: 404 on row 2 continues batch to row 3, blank recordId is Invalid, failed_rows.xlsx captures rows 2 & 4
    server.reset().await;
    let del_xlsx = dir2.path().join("del.xlsx");
    write_delete_xlsx(
        &del_xlsx,
        &[
            ("2700020596A", Some(111)),
            ("2700020596A", Some(388261169)),
            ("2700020596A", None),
        ],
    );

    Mock::given(method("GET"))
        .and(path(format!("{DETAIL_PATH}/111")))
        .respond_with(ResponseTemplate::new(404).set_body_string("gone"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{DETAIL_PATH}/388261169")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "medicalRecordInfo": {"patientId": 372954970}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{DELETE_PATH}/388261169")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;

    let del_res = svc2
        .run_batch(
            base_req(
                BatchMode::Delete,
                &del_xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert!(!del_res.summary.aborted);
    assert_eq!(del_res.summary.count(RowStatus::Failed), 1);
    assert_eq!(del_res.summary.deleted(), 1);
    assert_eq!(del_res.summary.count(RowStatus::Invalid), 1);
    assert!(del_res.has_failed_rows_xlsx);

    let mut failed_wb = open_workbook_auto(del_res.run_dir.join(FAILED_ROWS_FILENAME)).unwrap();
    let failed_range = failed_wb.worksheet_range("Dữ liệu").unwrap();
    let failed_rows: Vec<Vec<Data>> = failed_range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(failed_rows.len(), 3); // header + row 2 + row 4
    assert_eq!(
        failed_rows[0].last().unwrap(),
        &Data::String(hssk_app::ERROR_COLUMN_HEADER.into())
    );
}

#[test]
fn batch_service_template_generation_for_create_update_delete() {
    let dir = tempdir().unwrap();
    let settings = make_settings("https://api.test", dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, store);

    let create_path = dir.path().join("create_tpl.xlsx");
    svc.generate_template(
        TEST_MODULE_ID,
        TemplateMode::Create,
        &create_path,
        None,
        true,
        true,
    )
    .unwrap();
    assert!(create_path.exists());

    let update_path = dir.path().join("update_tpl.xlsx");
    svc.generate_template(
        TEST_MODULE_ID,
        TemplateMode::Update,
        &update_path,
        None,
        false,
        false,
    )
    .unwrap();
    let mut wb_upd = open_workbook_auto(&update_path).unwrap();
    let r_upd = wb_upd.worksheet_range("Dữ liệu").unwrap();
    let mut rows_upd = r_upd.rows();
    let banner_upd: Vec<String> = rows_upd
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        banner_upd,
        vec![
            "THÔNG TIN HÀNH CHÍNH",
            "KHÁM THỂ LỰC",
            "KHÁM LÂM SÀNG",
            "KẾT LUẬN"
        ]
    );
    let hdrs_upd: Vec<String> = rows_upd
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(
        &hdrs_upd[..6],
        &[
            "STT",
            "Họ và tên",
            "Ngày tháng năm sinh",
            "Giới tính",
            "Mã định danh",
            "Mã hồ sơ"
        ]
    );
    assert!(hdrs_upd.contains(&"Mã hồ sơ".to_string()));
    assert!(hdrs_upd.contains(&"Mã định danh".to_string()));
    assert!(hdrs_upd.contains(&"Chẩn đoán".to_string()));
    let hints_upd: Vec<String> = rows_upd
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(hints_upd.len(), hdrs_upd.len());
    assert_eq!(
        hints_upd.iter().filter(|s| !s.trim().is_empty()).count(),
        hdrs_upd.len()
    );

    let delete_path = dir.path().join("delete_tpl.xlsx");
    svc.generate_template(
        TEST_MODULE_ID,
        TemplateMode::Delete,
        &delete_path,
        None,
        false,
        false,
    )
    .unwrap();
    let mut wb_del = open_workbook_auto(&delete_path).unwrap();
    let r_del = wb_del.worksheet_range("Dữ liệu").unwrap();
    let mut rows_del = r_del.rows();
    let banner_del: Vec<String> = rows_del
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(banner_del, vec!["THÔNG TIN HÀNH CHÍNH"]);
    let hdrs_del: Vec<String> = rows_del
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(hdrs_del, vec!["Mã định danh", "Mã hồ sơ"]);
    let hints_del: Vec<String> = rows_del
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(hints_del.len(), 2);
    assert!(hints_del.iter().all(|s| !s.trim().is_empty()));
}

#[tokio::test]
async fn batch_service_run_batch_attaches_profile_context_headers() {
    use wiremock::matchers::header;

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());

    let profile = ProfileData {
        display_name: "Trạm Y tế".into(),
        username: "yt_27084_u".into(),
        healthfacilities_id: Some("27084".into()),
        role_type: Some("2".into()),
        doctor_id: Some("999".into()),
        province_id: Some("27".into()),
        district_id: Some("256".into()),
        ward_id: Some("09190".into()),
        village_id: Some("12".into()),
        captured_at: 0.0,
    };
    let expected_per_data = profile.per_data_header().expect("per_data_header");
    save_profile(&settings, &profile).unwrap();

    let xlsx = dir.path().join("header_ctx.xlsx");
    write_create_xlsx(&xlsx, &[("2700020596A", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(header("health_facility_id", "27084"))
        .and(header("role_type", "2"))
        .and(header("doctor_id", "999"))
        .and(header("per_data", expected_per_data.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 777, "medicalIdentifierCode": "2700020596A"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .and(header("health_facility_id", "27084"))
        .and(header("role_type", "2"))
        .and(header("doctor_id", "999"))
        .and(header("per_data", expected_per_data.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": {"medicalRecordId": 88801}
        })))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, store);
    let outcome = svc
        .run_batch(
            base_req(
                BatchMode::Create,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap();

    assert!(!outcome.summary.aborted);
    assert_eq!(outcome.summary.created(), 1);
}

#[tokio::test]
async fn health_checkup_mismatched_facility_fails_without_network_or_ledger_write() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());

    let profile = ProfileData {
        display_name: "Trạm Y tế 27084".into(),
        username: "tyt_27084_admin".into(),
        healthfacilities_id: Some("27084".into()),
        ..Default::default()
    };
    save_profile(&settings, &profile).unwrap();

    // Expect zero outbound requests on any endpoint
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let module = HealthCheckupModule;
    let mapping = MappingProfileService::new(settings.clone())
        .with_workspace_config_dir(None)
        .load_for_mode(&module, BatchMode::Create, None)
        .unwrap();
    let mut headers: Vec<String> = mapping.columns.keys().cloned().collect();
    headers.push(OFFICIAL_FACILITY_COLUMN_HEADER.to_string());

    let xlsx = dir.path().join("checkup_mismatch.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    for (col_idx, hdr) in headers.iter().enumerate() {
        ws.write_string(0, col_idx as u16, hdr).unwrap();
    }
    for (col_idx, hdr) in headers.iter().enumerate() {
        let val = match hdr.as_str() {
            "Họ và tên*" => Some("Nguyễn Văn An"),
            "Ngày tháng năm sinh*" => Some("01/01/1990"),
            "Giới tính*" => Some("Nam"),
            "Số CCCD/Mã định danh công dân*" => Some("079099000123"),
            "Tỉnh/Thành phố nơi ở hiện tại*" => Some("Thành phố Hà Nội"),
            "Xã/Phường nơi ở hiện tại*" => Some("Phường Ba Đình"),
            "Đối tượng Khám sức khỏe*" => {
                Some("KSK: Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc")
            }
            "Cân nặng (kg)*" => Some("65"),
            "Chiều cao (cm)*" => Some("170"),
            "Phân loại thể lực*" => Some("1"),
            "Ngày khám*" => Some("17/06/2026"),
            "Phân loại sức khỏe*" => Some("1"),
            "Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)" => Some("Z00.0"),
            "Ngày kết luận*" => Some("17/06/2026"),
            "Bác sĩ kết luận*" => Some("BS. Nguyễn Thị Hoa"),
            h if h == OFFICIAL_FACILITY_COLUMN_HEADER => Some("99999"),
            _ => None,
        };
        if let Some(text) = val {
            ws.write_string(1, col_idx as u16, text).unwrap();
        }
    }
    wb.save(&xlsx).unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let mapping_svc = MappingProfileService::new(settings.clone()).with_workspace_config_dir(None);
    let svc = BatchService::with_store(
        settings,
        ModuleRegistry::with_builtin_modules(),
        store.clone(),
    )
    .with_mapping_service(mapping_svc);
    let req = BatchRunRequest {
        module_id: "health-checkup".to_string(),
        batch_mode: BatchMode::Create,
        input_path: xlsx,
        explicit_mapping: None,
        execution_mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        delay_override: Some(0.0),
        reset_ledger: false,
        retry_pending: false,
        token: Some(Zeroizing::new("tok".to_string())),
        token_exp_unix: None,
        profile: Some(profile),
        cancel: CancellationToken::new(),
    };

    let outcome = svc.run_batch(req, Callbacks::default()).await.unwrap();
    assert_eq!(outcome.summary.count(RowStatus::Invalid), 1);
    assert_eq!(
        outcome.results[0].msgs[0].code,
        MessageCode::RowFacilityMismatch
    );
    assert_eq!(outcome.results[0].msgs[0].str_param("excel"), "99999");
    assert_eq!(outcome.results[0].msgs[0].str_param("account"), "27084");
    assert!(outcome.has_failed_rows_xlsx);
    assert!(outcome.run_dir.join(FAILED_ROWS_FILENAME).is_file());
    assert_eq!(
        store
            .get_state("health-checkup", "079099000123|17/06/2026 07:00:00")
            .unwrap(),
        None
    );

    let received = server.received_requests().await.unwrap();
    assert!(
        received.is_empty(),
        "expected 0 HTTP calls on facility mismatch, got {}",
        received.len()
    );
}
