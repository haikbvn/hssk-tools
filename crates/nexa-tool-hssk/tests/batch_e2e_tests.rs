//! End-to-end wiremock Create / Delete `HsskBatchService` integration tests for
//! `HealthCheckupModule` (`hssk:health-checkup`), including SQLite WAL `runs` history,
//! `failed_rows.xlsx`, `NexaFormBoundary` multipart parity, and `"hssk:health-checkup"`
//! ledger round-trip into `HsskAutofillService`.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use calamine::{Data, Reader, open_workbook_auto};
use serde_json::{Value, json};
use tempfile::tempdir;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};
use zeroize::Zeroizing;

use nexa_platform::CancellationToken;
use nexa_platform::config::AppSettings;
use nexa_platform::events::{LogEvent, LogLevel, MessageCode, RowStatus};
use nexa_platform::secrets::{InMemorySecretStore, SecretStore, TokenData};
use nexa_platform::storage::{
    LedgerState, PendingMutationOutcome, RunFilter, SqliteStore, StateStore, ledger_namespace,
};
use nexa_tool_hssk::auth::{HSSK_TOKEN_SECRET_KEY, hssk_vault};
use nexa_tool_hssk::health_checkup::api::{
    CREATE_PATH, DELETE_4210_PATH, EXAM_OBJECT_PATH, HEALTHCHECK_DETAILS_PATH, ICD10_PATH,
    PATIENT_DETAIL_PATH, PATIENT_INSURANCE_PATH, TYPE_EXAM_PATH,
};
use nexa_tool_hssk::patient::SEARCH_PATH;
use nexa_tool_hssk::{
    BatchMode, BatchRunRequest, Callbacks, ERROR_COLUMN_HEADER, ExecutionMode,
    FAILED_ROWS_FILENAME, HSSK_TOOL_ID, HealthCheckupModule, HsskAutofillService, HsskBatchService,
    HsskConfig, HsskMappingService, LiveConfirmation, ModuleRegistry,
    OFFICIAL_FACILITY_COLUMN_HEADER, ProfileData, RunLock, TemplateMode, read_rows, save_profile,
};

const TEST_MODULE_ID: &str = "health-checkup";

fn test_ledger_ns() -> String {
    ledger_namespace(HSSK_TOOL_ID, TEST_MODULE_ID)
}

struct SeqResponder {
    replies: Arc<Mutex<Vec<ResponseTemplate>>>,
    captured_multipart: Arc<Mutex<Vec<(String, String)>>>,
}

impl SeqResponder {
    fn new(replies: Vec<ResponseTemplate>) -> Self {
        Self {
            replies: Arc::new(Mutex::new(replies)),
            captured_multipart: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl Respond for SeqResponder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let ct = request
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let body = String::from_utf8_lossy(&request.body).into_owned();
        self.captured_multipart.lock().unwrap().push((ct, body));

        let mut q = self.replies.lock().unwrap();
        if q.len() > 1 {
            q.remove(0)
        } else {
            q[0].clone()
        }
    }
}

fn make_settings_and_config(base_url: &str, tmp: &Path) -> (AppSettings, HsskConfig) {
    let settings = AppSettings::with_dirs(tmp.join("data"), tmp.join("cfg"));
    let mut cfg = HsskConfig {
        base_url: base_url.to_string(),
        ..HsskConfig::default()
    };
    cfg.http.request_delay = 0.0;
    cfg.http.jitter = 0.0;
    cfg.http.max_retries = 2;
    cfg.http.backoff_base = 0.0;
    cfg.http.backoff_cap = 0.0;
    cfg.http.circuit_breaker_threshold = 3;
    cfg.http.connect_timeout = 2.0;
    cfg.http.read_timeout = 2.0;
    (settings, cfg)
}

fn make_batch_service(
    settings: AppSettings,
    config: HsskConfig,
    store: Arc<dyn StateStore>,
) -> HsskBatchService {
    let secrets = Arc::new(InMemorySecretStore::new());
    hssk_vault(&settings, Arc::clone(&secrets))
        .save_json_secret(
            HSSK_TOKEN_SECRET_KEY,
            &TokenData::from_token("tok-test", None),
        )
        .expect("seed test token");
    let secrets: Arc<dyn SecretStore> = secrets;
    let registry = ModuleRegistry::with_builtin_modules();
    let mapping_svc = HsskMappingService::new(settings.clone()).with_workspace_config_dir(None);
    HsskBatchService::with_backends(settings, config, registry, store, secrets)
        .with_mapping_service(mapping_svc)
}

async fn mount_checkup_support_mocks(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(PATIENT_DETAIL_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "patientId": 372954970,
                "medicalIdentifierCode": "HS372954970",
                "fullname": "Nguyễn Văn An",
                "birthday": "1990-01-01T00:00:00.000Z",
                "genderId": "male",
                "identification": "079099000123",
                "newCurrentProvinceId": "24",
                "newCurrentWardId": "09334",
                "newProvinceId": "24",
                "newWardId": "09334",
                "jobId": 4
            }
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(PATIENT_INSURANCE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(TYPE_EXAM_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "id": 100, "groupType": 3, "nameVi": "Khám sức khỏe" }]
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(EXAM_OBJECT_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{
                "objectId": 100,
                "codeVi": "100",
                "nameVi": "Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc"
            }]
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(ICD10_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "icd10Id": 10, "codeVi": "Z00.0", "nameVi": "Khám chung" }]
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path(HEALTHCHECK_DETAILS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] })))
        .mount(server)
        .await;
}

fn write_create_xlsx(path: &Path, rows: &[(&str, &str)]) {
    let mapping = HsskMappingService::new(AppSettings::default())
        .with_workspace_config_dir(None)
        .load_for_mode(&HealthCheckupModule, BatchMode::Create, None)
        .unwrap();
    let headers: Vec<String> = mapping.columns.keys().cloned().collect();

    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    for (col_idx, hdr) in headers.iter().enumerate() {
        ws.write_string(0, col_idx as u16, hdr).unwrap();
    }
    for (idx, (id, exam_date)) in rows.iter().enumerate() {
        let r = (idx + 1) as u32;
        for (col_idx, hdr) in headers.iter().enumerate() {
            let val = match hdr.as_str() {
                "Họ và tên*" => Some("Nguyễn Văn An"),
                "Ngày tháng năm sinh*" => Some("01/01/1990"),
                "Giới tính*" => Some("Nam"),
                "Số CCCD/Mã định danh công dân*" => (!id.is_empty()).then_some(*id),
                "Tỉnh/Thành phố nơi ở hiện tại*" => Some("Thành phố Hà Nội"),
                "Xã/Phường nơi ở hiện tại*" => Some("Phường Ba Đình"),
                "Đối tượng Khám sức khỏe*" => {
                    Some("KSK: Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc")
                }
                "Cân nặng (kg)*" => Some("65"),
                "Chiều cao (cm)*" => Some("170"),
                "Phân loại thể lực*" => Some("1"),
                "Ngày khám*" => Some(*exam_date),
                "Phân loại sức khỏe*" => Some("1"),
                "Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)" => Some("Z00.0"),
                "Ngày kết luận*" => Some(*exam_date),
                "Bác sĩ kết luận*" => Some("BS. Nguyễn Thị Hoa"),
                _ => None,
            };
            if let Some(text) = val {
                ws.write_string(r, col_idx as u16, text).unwrap();
            }
        }
    }
    wb.save(path).unwrap();
}

fn write_delete_xlsx(path: &Path, rows: &[(&str, Option<i64>)]) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
        .unwrap();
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
async fn batch_service_create_dry_run_pending_recovery_autofill_roundtrip_and_history() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());
    let ns = test_ledger_ns();
    assert_eq!(ns, "hssk:health-checkup");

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
    write_create_xlsx(&xlsx, &[("079099000123", "17/06/2026"), ("", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 372954970, "identification": "079099000123", "fullname": "Nguyễn Văn An"}]}
        })))
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings.clone(), config.clone(), store.clone());

    // 1. Dry-run: writes payload & search dump + failed_rows.xlsx for invalid row 3, zero create calls, zero ledger
    let dry = svc
        .run_batch(
            base_req(BatchMode::Create, &xlsx, ExecutionMode::DryRun),
            Callbacks::default(),
        )
        .await
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.tool_id, HSSK_TOOL_ID);
    assert_eq!(dry.workflow_id, TEST_MODULE_ID);
    assert_eq!(dry.summary.count(RowStatus::DryRunOk), 1);
    assert_eq!(dry.summary.count(RowStatus::Invalid), 1);
    assert!(dry.run_dir.join("first_search_response.json").exists());
    assert!(dry.run_dir.join("payloads/row_2.json").exists());
    assert!(dry.has_results_xlsx);
    assert!(dry.has_failed_rows_xlsx);
    assert!(dry.run_dir.join(FAILED_ROWS_FILENAME).exists());
    assert!(!store.has_pending(&ns).unwrap());
    assert_eq!(
        store.get_state(&ns, "079099000123|17/06/2026").unwrap(),
        None
    );

    // 2. Live run 1: create returns 400 -> Failed + pending marker written in SQLite under "hssk:health-checkup"
    let seq = SeqResponder::new(vec![
        ResponseTemplate::new(400).set_body_json(json!({"message": "simulated interrupted send"})),
        ResponseTemplate::new(200)
            .set_body_json(json!({"code": 200, "data": {"medicalRecordId": 555}})),
    ]);
    let captured_multipart = seq.captured_multipart.clone();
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
        store.get_state(&ns, "079099000123|17/06/2026").unwrap(),
        Some(LedgerState::Pending)
    );
    // Bare workflow id must NOT be polluted
    assert_eq!(
        store
            .get_state(TEST_MODULE_ID, "079099000123|17/06/2026")
            .unwrap(),
        None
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

    // 4. Explicitly allow retry for that key. A regular live run can now create it.
    assert_eq!(
        svc.clear_pending_entry(TEST_MODULE_ID, "079099000123|17/06/2026")
            .unwrap(),
        PendingMutationOutcome::Applied
    );
    let req3 = base_req(
        BatchMode::Create,
        &xlsx,
        ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
    );
    let live3 = svc.run_batch(req3, Callbacks::default()).await.unwrap();
    assert_eq!(live3.summary.created(), 1);
    assert!(!svc.has_pending_ledger(TEST_MODULE_ID).unwrap());
    assert_eq!(
        store
            .lookup_record_id(&ns, "079099000123|17/06/2026")
            .unwrap()
            .as_deref(),
        Some("555")
    );

    {
        let mp_reqs = captured_multipart.lock().unwrap();
        assert_eq!(mp_reqs.len(), 2);
        for (ct, body) in mp_reqs.iter() {
            assert!(
                ct.starts_with("multipart/form-data; boundary=----NexaFormBoundary"),
                "expected NexaFormBoundary Content-Type, got {ct}"
            );
            assert!(
                body.contains("name=\"dto\""),
                "expected multipart field 'dto' in request body"
            );
        }
    }

    // 4b. Offline HsskAutofillService reads back record_id=555 written by HsskBatchService under "hssk:health-checkup"!
    let del_blank_xlsx = dir.path().join("delete_for_autofill.xlsx");
    write_delete_xlsx(&del_blank_xlsx, &[("079099000123", None)]);
    let autofill = HsskAutofillService::new(
        store.clone(),
        HsskMappingService::new(settings.clone()).with_workspace_config_dir(None),
        config.clone(),
    );
    let af_summary = autofill
        .autofill_workbook(&HealthCheckupModule, &del_blank_xlsx, None, None)
        .unwrap();
    assert_eq!(af_summary.total_rows, 1);
    assert_eq!(af_summary.matched, 1);
    assert_eq!(af_summary.matched_offline, 1);
    assert_eq!(af_summary.unmatched, 0);
    let mut af_wb = open_workbook_auto(&af_summary.output_path).unwrap();
    let af_rows: Vec<Vec<Data>> = af_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(af_rows[1][1], Data::Float(555.0));

    // 5. Mark a different pending key done without a record ID. Both done rows must skip.
    let reviewed_key = "079099000123|18/06/2026";
    store.mark_pending(&ns, reviewed_key, 100.0).unwrap();
    assert_eq!(
        svc.resolve_pending_done(TEST_MODULE_ID, reviewed_key, Some("372954970"), None)
            .unwrap(),
        PendingMutationOutcome::Applied
    );
    write_create_xlsx(
        &xlsx,
        &[
            ("079099000123", "17/06/2026"),
            ("079099000123", "18/06/2026"),
        ],
    );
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
    assert_eq!(live4.summary.count(RowStatus::SkippedAlready), 2);
    assert_eq!(live4.summary.created(), 0);
    assert_eq!(live4.results[0].record_id, Some(json!(555)));
    assert_eq!(live4.results[1].record_id, None);

    // 6. Verify runs recorded in SQLite history with tool_id="hssk", workflow_id="health-checkup"
    let all_runs = store.list_runs(&RunFilter::default()).unwrap();
    assert_eq!(all_runs.len(), 5);
    let live_runs = store
        .list_runs(&RunFilter {
            tool_id: Some(HSSK_TOOL_ID.to_string()),
            workflow_id: Some(TEST_MODULE_ID.to_string()),
            kind: Some("create".to_string()),
            dry_run: Some(false),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(live_runs.len(), 4);

    // 7. Reset module ledger clears "hssk:health-checkup" entries
    svc.reset_module_ledger(TEST_MODULE_ID).unwrap();
    assert_eq!(
        store.get_state(&ns, "079099000123|17/06/2026").unwrap(),
        None
    );
}

#[tokio::test]
async fn batch_service_missing_facility_id_and_drift_dedup_and_search_dumps() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, config, store);

    // 1. Missing healthfacilitiesId (no profile, no default) -> per-row Invalid, zero create calls
    let xlsx_one = dir.path().join("one.xlsx");
    write_create_xlsx(&xlsx_one, &[("079099000123", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "identification": "079099000123"}]}
        })))
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;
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
        &[
            ("079099000123", "17/06/2026"),
            ("079099000124", "17/06/2026"),
        ],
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
async fn batch_service_delete_dry_run_and_record_only_post() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, config, store.clone());

    let xlsx = dir.path().join("del.xlsx");
    write_delete_xlsx(&xlsx, &[("079099000123", Some(388261169))]);

    let captured_bodies: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured_bodies.clone();

    Mock::given(method("POST"))
        .and(path(DELETE_4210_PATH))
        .respond_with(move |req: &Request| {
            let v: Value = serde_json::from_slice(&req.body).unwrap();
            cap_clone.lock().unwrap().push(v);
            ResponseTemplate::new(200)
                .set_body_json(json!({ "code": 200, "message": "Thành công" }))
        })
        .expect(1)
        .mount(&server)
        .await;

    // 1. Dry-run writes marker and sends 0 delete POSTs (and 0 detail GETs)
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

    // 2. Live sends record-only JSON POST {"medicalRecordId": 388261169} to DELETE_4210_PATH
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
    assert_eq!(live.results[0].patient_id, None);

    let reqs = captured_bodies.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0], json!({ "medicalRecordId": 388261169 }));

    let del_runs = store
        .list_runs(&RunFilter {
            tool_id: Some(HSSK_TOOL_ID.to_string()),
            workflow_id: Some(TEST_MODULE_ID.to_string()),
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
    let (settings, mut config) = make_settings_and_config(&server.uri(), dir.path());
    config.http.backoff_base = 30.0;
    config.http.backoff_cap = 30.0;
    config.http.max_retries = 2;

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
    write_create_xlsx(&xlsx, &[("079099000123", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "identification": "079099000123"}]}
        })))
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "30"))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings.clone(), config, store.clone());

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

    // Per-tool RunLock was released cleanly!
    let _lock = RunLock::acquire_for_tool(&settings, HSSK_TOOL_ID).unwrap();

    let runs = store.list_runs(&RunFilter::default()).unwrap();
    assert_eq!(runs.len(), 1);
    assert!(runs[0].aborted);
}

#[tokio::test]
async fn batch_service_edge_cases_empty_search_no_record_id_and_delete_404() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings.clone(), config.clone(), store.clone());

    // 1. Legitimate empty search emits 0 drift logs, saves search_response_row_2.json, respects limit=1
    let xlsx_two = dir.path().join("two.xlsx");
    write_create_xlsx(
        &xlsx_two,
        &[
            ("079099000123", "17/06/2026"),
            ("079099000124", "17/06/2026"),
        ],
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
            "data": {"content": [{"patientId": 1, "identification": "079099000123", "fullname": "An"}]}
        })))
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;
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

    // 3. Delete: 404 on row 2 continues batch to row 3, blank recordId is Invalid, failed_rows.xlsx captures rows 2 & 4
    let dir2 = tempdir().unwrap();
    let (s2, c2) = make_settings_and_config(&server.uri(), dir2.path());
    let svc2 = make_batch_service(s2, c2, Arc::new(SqliteStore::open_in_memory().unwrap()));
    server.reset().await;
    let del_xlsx = dir2.path().join("del.xlsx");
    write_delete_xlsx(
        &del_xlsx,
        &[
            ("079099000123", Some(111)),
            ("079099000123", Some(388261169)),
            ("079099000123", None),
        ],
    );

    Mock::given(method("POST"))
        .and(path(DELETE_4210_PATH))
        .and(body_json(json!({ "medicalRecordId": 111 })))
        .respond_with(ResponseTemplate::new(404).set_body_string("gone"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(DELETE_4210_PATH))
        .and(body_json(json!({ "medicalRecordId": 388261169 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 200 })))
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
        &Data::String(ERROR_COLUMN_HEADER.into())
    );
}

#[test]
fn batch_service_template_generation_for_create_and_delete() {
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config("https://api.test", dir.path());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, config, store);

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

    let mut wb_create = open_workbook_auto(&create_path).unwrap();
    let sheets = wb_create.sheet_names().to_vec();
    assert_eq!(
        sheets,
        vec![
            "Dữ liệu",
            "DM Mã đối tượng KSK",
            "DM Địa chỉ",
            "DM Nghề nghiệp"
        ]
    );
    let r_create = wb_create.worksheet_range("Dữ liệu").unwrap();
    let mut rows_create = r_create.rows();
    let section_banner: Vec<String> = rows_create
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        section_banner,
        vec![
            "I. THÔNG TIN HÀNH CHÍNH",
            "II. KHÁM THỂ LỰC",
            "III. KHÁM LÂM SÀNG",
            "IV. KẾT QUẢ CẬN LÂM SÀNG",
            "V. KẾT LUẬN"
        ]
    );
    let _subgroups = rows_create.next().unwrap();
    let hdrs_create: Vec<String> = rows_create
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(hdrs_create.len(), 107);
    assert_eq!(hdrs_create[0], "TT");
    assert_eq!(hdrs_create[1], "Họ và tên*");
    assert_eq!(hdrs_create[4], "Số CCCD/Mã định danh công dân*");
    let hints_create: Vec<String> = rows_create
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(hints_create.len(), 107);

    let mapping = HsskMappingService::new(AppSettings::default())
        .with_workspace_config_dir(None)
        .load_for_mode(&HealthCheckupModule, BatchMode::Create, None)
        .unwrap();
    let mut read_warnings = Vec::new();
    let example_rows = read_rows(&create_path, &mapping, Some(|m| read_warnings.push(m))).unwrap();
    assert!(read_warnings.is_empty(), "warnings: {read_warnings:?}");
    assert_eq!(example_rows.len(), 2);
    assert_eq!(example_rows[0].row_index, 5);
    assert_eq!(example_rows[1].row_index, 6);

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
    assert_eq!(hdrs_del, vec!["Số CCCD/Mã định danh công dân*", "Mã hồ sơ"]);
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
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());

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
    write_create_xlsx(&xlsx, &[("079099000123", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(header("health_facility_id", "27084"))
        .and(header("role_type", "2"))
        .and(header("doctor_id", "999"))
        .and(header("per_data", expected_per_data.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 777, "identification": "079099000123"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;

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
    let svc = make_batch_service(settings, config, store);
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
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());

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
    let mapping = HsskMappingService::new(settings.clone())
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
    let svc = make_batch_service(settings, config, store.clone());
    let req = BatchRunRequest {
        module_id: TEST_MODULE_ID.to_string(),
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
            .get_state(&test_ledger_ns(), "079099000123|17/06/2026 07:00:00")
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

#[tokio::test]
async fn create_http_200_html_stays_pending_verify() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());
    let ns = test_ledger_ns();

    save_profile(
        &settings,
        &ProfileData {
            display_name: "Trạm Y tế".into(),
            username: "yt_27084_u".into(),
            healthfacilities_id: Some("27084".into()),
            ..Default::default()
        },
    )
    .unwrap();

    let xlsx = dir.path().join("html_200.xlsx");
    write_create_xlsx(&xlsx, &[("079099000123", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 372954970, "identification": "079099000123"}]}
        })))
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>login</html>"))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, config, store.clone());
    let out = svc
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

    assert!(!out.summary.aborted);
    assert_eq!(out.summary.created(), 0);
    assert_eq!(out.summary.count(RowStatus::PendingVerify), 1);
    assert_eq!(out.results[0].status, RowStatus::PendingVerify);
    assert_eq!(
        store.get_state(&ns, "079099000123|17/06/2026").unwrap(),
        Some(LedgerState::Pending)
    );
}

#[tokio::test]
async fn create_valid_json_without_record_id_still_marks_done() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());
    let ns = test_ledger_ns();

    save_profile(
        &settings,
        &ProfileData {
            display_name: "Trạm Y tế".into(),
            username: "yt_27084_u".into(),
            healthfacilities_id: Some("27084".into()),
            ..Default::default()
        },
    )
    .unwrap();

    let xlsx = dir.path().join("ok_no_rid.xlsx");
    write_create_xlsx(&xlsx, &[("079099000123", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 372954970, "identification": "079099000123"}]}
        })))
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "ok"})))
        .expect(1)
        .mount(&server)
        .await;

    let logs: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, config, store.clone());
    let out = svc
        .run_batch(
            base_req(
                BatchMode::Create,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks {
                on_log: Arc::new(move |ev| logs_cb.lock().unwrap().push(ev)),
                ..Callbacks::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(out.summary.created(), 1);
    assert!(out.results[0].record_id.is_none());
    assert!(
        logs.lock()
            .unwrap()
            .iter()
            .any(|e| e.code == Some(MessageCode::LogNoRecordId))
    );
    assert_eq!(
        store.get_state(&ns, "079099000123|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
}

#[tokio::test]
async fn delete_http_200_html_fails_not_deleted() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());

    let xlsx = dir.path().join("del_html.xlsx");
    write_delete_xlsx(&xlsx, &[("079099000123", Some(388261169))]);

    Mock::given(method("POST"))
        .and(path(DELETE_4210_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>login</html>"))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, config, store);
    let out = svc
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

    assert_eq!(out.summary.deleted(), 0);
    assert_eq!(out.summary.count(RowStatus::Failed), 1);
    assert_eq!(out.results[0].status, RowStatus::Failed);
}

#[tokio::test]
async fn create_http_503_does_not_retry_through_hssk_api_client_and_stays_pending_verify() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, mut config) = make_settings_and_config(&server.uri(), dir.path());
    config.http.max_retries = 2;
    let ns = test_ledger_ns();

    save_profile(
        &settings,
        &ProfileData {
            display_name: "Trạm Y tế".into(),
            username: "yt_27084_u".into(),
            healthfacilities_id: Some("27084".into()),
            ..Default::default()
        },
    )
    .unwrap();

    let xlsx = dir.path().join("create_503.xlsx");
    write_create_xlsx(&xlsx, &[("079099000123", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 372954970, "identification": "079099000123"}]}
        })))
        .mount(&server)
        .await;
    mount_checkup_support_mocks(&server).await;
    Mock::given(method("POST"))
        .and(path(CREATE_PATH))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings, config, store.clone());
    let out = svc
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

    assert!(!out.summary.aborted);
    assert_eq!(out.summary.created(), 0);
    assert_eq!(out.summary.count(RowStatus::PendingVerify), 1);
    assert_eq!(
        store.get_state(&ns, "079099000123|17/06/2026").unwrap(),
        Some(LedgerState::Pending)
    );
    let create_hits = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == CREATE_PATH)
        .count();
    assert_eq!(create_hits, 1);
}

#[tokio::test]
async fn cli_batch_hydrates_missing_profile_and_enforces_column_dc() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let (settings, config) = make_settings_and_config(&server.uri(), dir.path());

    // Build a Create workbook with Column DC populated as "99999".
    let module = HealthCheckupModule;
    let mapping = HsskMappingService::new(settings.clone())
        .with_workspace_config_dir(None)
        .load_for_mode(&module, BatchMode::Create, None)
        .unwrap();
    let mut headers: Vec<String> = mapping.columns.keys().cloned().collect();
    headers.push(OFFICIAL_FACILITY_COLUMN_HEADER.to_string());

    let xlsx = dir.path().join("column_dc_mismatch.xlsx");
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

    // 1. Even with profile.json absent and sys-users failing (500), live mode MUST refuse
    //    to bypass populated Column DC rather than silently letting row pass.
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let svc = make_batch_service(settings.clone(), config, store);
    let err = svc
        .run_batch(
            base_req(
                BatchMode::Create,
                &xlsx,
                ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
            ),
            Callbacks::default(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, nexa_platform::errors::NexaError::Config(ref msg) if msg.contains("Column DC")),
        "expected NexaError::Config mentioning Column DC, got {err:?}"
    );

    // 2. When sys-users/?isLogin=true succeeds, missing profile.json is hydrated on demand
    //    and Column DC mismatch ("99999" != "27084") blocks the row before any patient search/create.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Trạm Y tế 27084",
                "username": "yt_27084_u",
                "healthfacilitiesId": "27084"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let out = svc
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
    assert_eq!(out.summary.count(RowStatus::Invalid), 1);
    assert_eq!(
        out.results[0].msgs[0].code,
        MessageCode::RowFacilityMismatch
    );
    assert_eq!(out.results[0].msgs[0].str_param("excel"), "99999");
    assert_eq!(out.results[0].msgs[0].str_param("account"), "27084");
    assert!(
        settings
            .provider_secrets_dir("hssk")
            .unwrap()
            .join("profile.json")
            .is_file(),
        "hydrated profile.json should be persisted for subsequent runs"
    );
}
