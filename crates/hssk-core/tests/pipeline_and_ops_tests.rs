//! Integration & parity tests for Plan 015c: `api/`, `pipeline/`, `report`, `maintenance`,
//! `support_bundle`, `updater`.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use calamine::{Data, Reader, open_workbook_auto};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};
use zeroize::Zeroizing;

use hssk_core::CancellationToken;
use hssk_core::api::adapters::{extract_patient_ref, extract_record_id, find_patient_list};
use hssk_core::api::client::ApiClient;
use hssk_core::api::{exams, patients, records};
use hssk_core::auth::{ProfileData, save_profile};
use hssk_core::config::{AuthHeaderProfile, Settings};
use hssk_core::errors::HsskError;
use hssk_core::events::{LogEvent, LogLevel, MessageCode, Msg, Status, render_en};
use hssk_core::excel::coerce::RANGES;
use hssk_core::maintenance::{find_old_runs, purge_runs};
use hssk_core::mapping::{MultiMatchPolicy, SearchSpec, filter_for_delete, load_mapping};
use hssk_core::pipeline::ledger::Ledger;
use hssk_core::pipeline::lock::RunLock;
use hssk_core::pipeline::results::RowOutcome;
use hssk_core::pipeline::runner::{
    Callbacks, RunOptions, estimate_batch_seconds, run, run_delete, run_update,
    token_expiry_warning,
};
use hssk_core::report;
use hssk_core::support_bundle::build_support_bundle;
use hssk_core::updater::{
    Asset, UpdateDownloadError, download_asset, extract_release_info, fetch_release_info, is_newer,
    parse_version, select_asset,
};
use zip::ZipArchive;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn parity_dir() -> PathBuf {
    repo_root().join("tests/fixtures/parity")
}

fn example_mapping_path() -> PathBuf {
    repo_root().join("config/mapping.example.yaml")
}

fn example_update_overlay_path() -> PathBuf {
    repo_root().join("config/mapping.update.example.yaml")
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

fn make_jwt(exp: Option<i64>) -> String {
    let hdr = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = match exp {
        Some(ts) => json!({"sub": "u", "exp": ts}).to_string(),
        None => json!({"sub": "u"}).to_string(),
    };
    let pay = URL_SAFE_NO_PAD.encode(payload);
    format!("{hdr}.{pay}.sigpart123456")
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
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

// ---------------------------------------------------------------------------
// 1. ApiClient: throttling, Retry-After, backoff, breaker, 401/403, cancel
// ---------------------------------------------------------------------------

#[tokio::test]
async fn api_client_throttles_sequentially_and_sends_headers() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/x"))
        .and(header("authorization", "Bearer tok-secret"))
        .and(header("accept", "*/*"))
        .and(header(
            "user-agent",
            format!("hssk-tools/{}", hssk_core::crate_version()).as_str(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(3)
        .mount(&server)
        .await;

    let mut s = make_settings(&server.uri(), dir.path());
    s.request_delay = 0.06;
    let mut client = ApiClient::new("tok-secret", s, CancellationToken::new(), None).unwrap();

    let start = Instant::now();
    for _ in 0..3 {
        let v = client.post("/x", Some(&json!({}))).await.unwrap();
        assert_eq!(v, json!({"ok": true}));
    }
    assert!(
        start.elapsed() >= Duration::from_millis(100),
        "expected >= 100ms delay across 3 sequential throttled requests, got {:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn api_client_honors_numeric_and_http_date_retry_after_and_logs_retry() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    let logs: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();

    let seq = SeqResponder(Arc::new(Mutex::new(vec![
        ResponseTemplate::new(429).insert_header("Retry-After", "0.08"),
        ResponseTemplate::new(200).set_body_json(json!({"ok": 1})),
    ])));

    Mock::given(method("POST"))
        .and(path("/num"))
        .respond_with(seq)
        .expect(2)
        .mount(&server)
        .await;

    let s = make_settings(&server.uri(), dir.path());
    let mut client = ApiClient::new(
        "tok",
        s.clone(),
        CancellationToken::new(),
        Some(Arc::new(move |ev| logs_cb.lock().unwrap().push(ev))),
    )
    .unwrap();

    let t0 = Instant::now();
    assert_eq!(
        client.post("/num", Some(&json!({}))).await.unwrap(),
        json!({"ok": 1})
    );
    assert!(t0.elapsed() >= Duration::from_millis(70));
    {
        let captured = logs.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].code, Some(MessageCode::LogRetry));
        assert_eq!(captured[0].params.get("attempt"), Some(&json!("1")));
        assert_eq!(captured[0].params.get("delay"), Some(&json!("0.1")));
    }

    // RFC 7231 HTTP-date in the future (~1-2s)
    let future = SystemTime::now() + Duration::from_secs(2);
    let http_date = httpdate::fmt_http_date(future);
    let seq_date = SeqResponder(Arc::new(Mutex::new(vec![
        ResponseTemplate::new(429).insert_header("Retry-After", http_date.as_str()),
        ResponseTemplate::new(200).set_body_json(json!({"ok": 2})),
    ])));
    Mock::given(method("POST"))
        .and(path("/date"))
        .respond_with(seq_date)
        .expect(2)
        .mount(&server)
        .await;

    let t1 = Instant::now();
    assert_eq!(
        client.post("/date", Some(&json!({}))).await.unwrap(),
        json!({"ok": 2})
    );
    assert!(t1.elapsed() >= Duration::from_millis(800));
}

#[tokio::test]
async fn api_client_circuit_breaker_status_ladder_and_cancel() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    let mut s = make_settings(&server.uri(), dir.path());
    s.max_retries = 1;
    s.circuit_breaker_threshold = 2;

    // 1. 403 -> ApiError, not retried, resets consecutive failures
    Mock::given(method("POST"))
        .and(path("/bad"))
        .respond_with(ResponseTemplate::new(403).set_body_string("forbidden"))
        .expect(1)
        .mount(&server)
        .await;
    let mut client = ApiClient::new("tok", s.clone(), CancellationToken::new(), None).unwrap();
    let err403 = client.post("/bad", Some(&json!({}))).await.unwrap_err();
    match err403 {
        HsskError::ApiError { status, body, .. } => {
            assert_eq!(status, Some(403));
            assert_eq!(body.as_deref(), Some("forbidden"));
        }
        other => panic!("expected ApiError, got {other:?}"),
    }
    assert_eq!(client.consecutive_failures(), 0);

    // 2. 503 x2 exhausted retries -> RateLimited twice -> opens circuit breaker (3rd call makes 0 HTTP requests!)
    Mock::given(method("POST"))
        .and(path("/flaky"))
        .respond_with(ResponseTemplate::new(503))
        .expect(4) // 2 calls * (1 + max_retries=1) = 4, NOT 6!
        .mount(&server)
        .await;

    assert!(matches!(
        client.post("/flaky", Some(&json!({}))).await.unwrap_err(),
        HsskError::RateLimited(_)
    ));
    assert_eq!(client.consecutive_failures(), 1);
    assert!(matches!(
        client.post("/flaky", Some(&json!({}))).await.unwrap_err(),
        HsskError::RateLimited(_)
    ));
    assert_eq!(client.consecutive_failures(), 2);

    // Breaker open now — zero HTTP calls issued
    let err_breaker = client.post("/flaky", Some(&json!({}))).await.unwrap_err();
    assert!(matches!(err_breaker, HsskError::RateLimited(msg) if msg.contains("circuit breaker")));

    // 3. 401 resets consecutive_failures and returns AuthExpired
    let mut s2 = make_settings(&server.uri(), dir.path());
    s2.circuit_breaker_threshold = 5;
    s2.max_retries = 1;
    Mock::given(method("POST"))
        .and(path("/auth"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/fail"))
        .respond_with(ResponseTemplate::new(500))
        .expect(2)
        .mount(&server)
        .await;
    let mut c2 = ApiClient::new("tok", s2, CancellationToken::new(), None).unwrap();
    assert!(matches!(
        c2.post("/fail", Some(&json!({}))).await.unwrap_err(),
        HsskError::RateLimited(_)
    ));
    assert_eq!(c2.consecutive_failures(), 1);
    assert!(matches!(
        c2.post("/auth", Some(&json!({}))).await.unwrap_err(),
        HsskError::AuthExpired(_)
    ));
    assert_eq!(c2.consecutive_failures(), 0);

    // 4. Empty 200 body -> Null, invalid JSON 200 -> Value::String
    Mock::given(method("POST"))
        .and(path("/empty"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/text"))
        .respond_with(ResponseTemplate::new(200).set_body_string("plain-ok"))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        c2.post("/empty", Some(&json!({}))).await.unwrap(),
        Value::Null
    );
    assert_eq!(
        c2.post("/text", Some(&json!({}))).await.unwrap(),
        Value::String("plain-ok".to_string())
    );

    // 5. CancellationToken aborts backoff immediately after reaching server once
    let server_cancel = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/slow"))
        .respond_with(ResponseTemplate::new(503).insert_header("Retry-After", "30"))
        .expect(1)
        .mount(&server_cancel)
        .await;
    let mut s_cancel = make_settings(&server_cancel.uri(), dir.path());
    s_cancel.backoff_base = 30.0;
    s_cancel.backoff_cap = 30.0;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut c_cancel = ApiClient::new("tok", s_cancel, cancel, None).unwrap();
    let t_cancel = Instant::now();
    let err = c_cancel.post("/slow", Some(&json!({}))).await.unwrap_err();
    assert!(matches!(err, HsskError::BatchCancelled));
    assert!(t_cancel.elapsed() < Duration::from_millis(500));

    // 6. Browser profile sends Origin/Referer/sec-ch-ua
    let mut s_browser = make_settings(&server.uri(), dir.path());
    s_browser.auth_header_profile = AuthHeaderProfile::Browser;
    s_browser.login_url = "https://hososuckhoe.com.vn".to_string();
    Mock::given(method("GET"))
        .and(path("/prof"))
        .and(header("origin", "https://hososuckhoe.com.vn"))
        .and(header("referer", "https://hososuckhoe.com.vn/"))
        .and(header("sec-ch-ua-mobile", "?0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": 1})))
        .expect(1)
        .mount(&server)
        .await;
    let mut c_browser = ApiClient::new("tok", s_browser, CancellationToken::new(), None).unwrap();
    assert_eq!(
        c_browser.get("/prof", None).await.unwrap(),
        json!({"ok": 1})
    );
}

// ---------------------------------------------------------------------------
// 2. Adapters & Patients resolution
// ---------------------------------------------------------------------------

#[tokio::test]
async fn adapters_and_patients_resolution_contracts() {
    // Narrow drift contracts
    let mut drift_hits = Vec::new();
    let empty = find_patient_list(
        &json!({"data": {"items": []}}),
        Some(&mut |d| drift_hits.push(d.to_string())),
    );
    assert!(empty.is_empty());
    assert!(drift_hits.is_empty());

    let empty_arr = find_patient_list(&json!([]), Some(&mut |d| drift_hits.push(d.to_string())));
    assert!(empty_arr.is_empty());
    assert!(drift_hits.is_empty());

    let bad_list = find_patient_list(
        &json!({"unexpected": "shape"}),
        Some(&mut |d| drift_hits.push(d.to_string())),
    );
    assert!(bad_list.is_empty());
    assert_eq!(drift_hits.len(), 1);

    // Detail ref extraction + drift
    let mut detail_drifts = Vec::new();
    let (pid_null, _) = extract_patient_ref(
        &json!({"medicalRecordInfo": {"patientId": null}}),
        Some(&mut |d| detail_drifts.push(d.to_string())),
    );
    assert!(pid_null.is_none());
    assert!(detail_drifts.is_empty());

    let (pid_bad, _) = extract_patient_ref(
        &json!({"junk": 1, "more": 2}),
        Some(&mut |d| detail_drifts.push(d.to_string())),
    );
    assert!(pid_bad.is_none());
    assert_eq!(detail_drifts.len(), 1);

    assert_eq!(extract_record_id(&json!({"id": 0})), Some(json!(0)));
    assert_eq!(extract_record_id(&json!({"data": 42})), Some(json!(42)));
    assert_eq!(
        extract_record_id(&json!({"data": {"medicalRecordId": 7}})),
        Some(json!(7))
    );
    assert_eq!(extract_record_id(&json!({"other": 1})), None);

    // Patients broadcast + exact match + multi_match + patientId=0
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "items": [
                    {"patientId": 1, "medicalIdentifierCode": "OTHER"},
                    {"patientId": 0, "medicalIdentifierCode": "2700020596A", "fullName": "Nguyễn Văn A"}
                ]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut client = ApiClient::new(
        "tok",
        make_settings(&server.uri(), dir.path()),
        CancellationToken::new(),
        None,
    )
    .unwrap();
    let mut raw_seen = false;
    let resolved = patients::resolve(
        &mut client,
        "2700020596A",
        &SearchSpec::default(),
        Some(&mut |_| raw_seen = true),
        None,
    )
    .await
    .unwrap();
    assert!(raw_seen);
    assert_eq!(resolved.patient_id, json!(0));
    assert_eq!(
        resolved.medical_identifier_code.as_deref(),
        Some("2700020596A")
    );
    assert_eq!(resolved.fullname.as_deref(), Some("Nguyễn Văn A"));

    // MultiMatch policies
    server.reset().await;
    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "items": [
                    {"patientId": 10, "medicalIdentifierCode": "A"},
                    {"patientId": 20, "medicalIdentifierCode": "B"}
                ]
            }
        })))
        .mount(&server)
        .await;

    let err_skip = patients::resolve(&mut client, "Q", &SearchSpec::default(), None, None)
        .await
        .unwrap_err();
    assert!(matches!(err_skip, HsskError::MultiMatch { .. }));

    let first_spec = SearchSpec {
        multi_match: MultiMatchPolicy::First,
        ..SearchSpec::default()
    };
    let picked = patients::resolve(&mut client, "Q", &first_spec, None, None)
        .await
        .unwrap();
    assert_eq!(picked.patient_id, json!(10));
}

// ---------------------------------------------------------------------------
// 3. Ledger & RunLock
// ---------------------------------------------------------------------------

#[test]
fn ledger_loads_python_parity_fixture_and_escapes_keys() {
    let led = Ledger::load(&parity_dir().join("sample_ledger.jsonl")).unwrap();
    assert_eq!(led.corrupt_lines, 1);

    let k1 = Ledger::make_key(Some("MIC001"), Some("17/06/2026 07:00:00"));
    assert!(led.done(&k1));
    assert!(!led.pending(&k1));
    assert_eq!(led.record_id(&k1), Some(&json!(9001)));

    let k2 = Ledger::make_key(Some("MIC002"), Some("18/06/2026 07:00:00"));
    assert!(!led.done(&k2));
    assert!(led.pending(&k2));
    assert!(led.has_pending());

    let k3 = Ledger::make_key(Some("ABC|DEF"), Some("19/06/2026 07:00:00"));
    assert!(led.done(&k3));
    assert_eq!(led.record_id(&k3), Some(&json!("rec-escaped")));

    assert_ne!(
        Ledger::make_key(Some("ABC|DEF"), Some("2024")),
        Ledger::make_key(Some("ABC"), Some("DEF|2024"))
    );
    assert_eq!(Ledger::make_key(None, None), "|");

    let dir = tempdir().unwrap();
    let p = dir.path().join("ledger.jsonl");
    fs::write(&p, "{\"recordId\": 1, \"ts\": 0}\n").unwrap();
    let clean = Ledger::load(&p).unwrap();
    assert_eq!(clean.corrupt_lines, 0);
    assert!(clean.is_empty());

    let mut writable = Ledger::load(&dir.path().join("w.jsonl")).unwrap();
    writable.mark_pending(&k2).unwrap();
    assert!(writable.has_pending());
    writable.mark_done(&k2, Some(json!(555))).unwrap();
    assert!(!writable.has_pending());
    assert!(writable.done(&k2));
    writable.reset().unwrap();
    assert!(!dir.path().join("w.jsonl").exists());
}

#[test]
fn run_lock_prevents_concurrent_holders_and_is_distinct_from_gui_lock() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let run_lock_path = settings.run_lock_file().unwrap();
    let gui_lock_path = settings.gui_lock_file().unwrap();
    assert_ne!(run_lock_path, gui_lock_path);
    assert_eq!(run_lock_path.file_name().unwrap(), "hssk.lock");

    let lock1 = RunLock::acquire(&run_lock_path).unwrap();
    let err = RunLock::acquire(&run_lock_path).err().unwrap();
    assert!(matches!(err, HsskError::AlreadyRunning));
    drop(lock1);

    let _lock2 = RunLock::acquire(&run_lock_path).unwrap();
}

// ---------------------------------------------------------------------------
// 4. Runner: create, pending/retry-pending, update, delete, facility guard, cancel
// ---------------------------------------------------------------------------

#[tokio::test]
async fn runner_create_pending_verify_and_retry_pending_recovery() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let s = make_settings(&server.uri(), dir.path());

    // Save profile with facility id
    save_profile(
        &s,
        &ProfileData {
            display_name: "Trạm Y tế".into(),
            username: "yt_27084_u".into(),
            healthfacilities_id: Some("27084".into()),
            captured_at: 0.0,
        },
    )
    .unwrap();

    let mapping = load_mapping(&example_mapping_path(), None).unwrap();
    let xlsx = dir.path().join("in.xlsx");
    write_create_xlsx(&xlsx, &[("2700020596A", "17/06/2026"), ("", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 372954970, "medicalIdentifierCode": "2700020596A", "fullname": "Nguyễn Văn An"}]}
        })))
        .mount(&server)
        .await;

    // First dry-run: writes payloads/row_2.json, first_search_response.json, zero create calls, zero ledger
    let dry = run(
        RunOptions {
            input_path: xlsx.clone(),
            mapping: mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: true,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(dry.count(Status::DryRunOk), 1);
    assert_eq!(dry.count(Status::Invalid), 1);
    assert!((dry.run_dir.join("first_search_response.json")).exists());
    assert!((dry.run_dir.join("payloads/row_2.json")).exists());
    assert!(!s.ledger_file().unwrap().exists());

    // Commit run 1: create returns 400 -> FAILED + pending marker written
    let seq = SeqResponder(Arc::new(Mutex::new(vec![
        ResponseTemplate::new(400).set_body_json(json!({"message": "simulated interrupted send"})),
        ResponseTemplate::new(200).set_body_json(json!({"data": {"medicalRecordId": 555}})),
    ])));
    let create_mock = Mock::given(method("POST"))
        .and(path(exams::CREATE_PATH))
        .respond_with(seq)
        .expect(2); // 1 in run1, 0 in run2, 1 in run3 (--retry-pending), 0 in run4
    create_mock.mount(&server).await;

    let run1 = run(
        RunOptions {
            input_path: xlsx.clone(),
            mapping: mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(run1.count(Status::Failed), 1);
    let ledger_text = fs::read_to_string(s.ledger_file().unwrap()).unwrap();
    assert!(ledger_text.contains("\"pending\":true"));

    // Run 2 without retry_pending -> PENDING_VERIFY, zero create requests
    let run2 = run(
        RunOptions {
            input_path: xlsx.clone(),
            mapping: mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(run2.count(Status::PendingVerify), 1);
    assert_eq!(run2.created(), 0);

    // Run 3 with retry_pending=true -> resends, succeeds, upgrades ledger
    let run3 = run(
        RunOptions {
            input_path: xlsx.clone(),
            mapping: mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: true,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(run3.created(), 1);

    // Run 4 -> SKIPPED_ALREADY
    let run4 = run(
        RunOptions {
            input_path: xlsx,
            mapping,
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s,
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(run4.count(Status::SkippedAlready), 1);
    assert_eq!(run4.created(), 0);
}

#[tokio::test]
async fn runner_missing_facility_id_and_drift_dedup_and_search_dumps() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let s = make_settings(&server.uri(), dir.path());
    let mapping = load_mapping(&example_mapping_path(), None).unwrap();

    // 1. Missing healthfacilitiesId (no profile, no default) -> per-row INVALID
    let xlsx_one = dir.path().join("one.xlsx");
    write_create_xlsx(&xlsx_one, &[("2700020596A", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "medicalIdentifierCode": "2700020596A"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(exams::CREATE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(0)
        .mount(&server)
        .await;

    let missing_fac = run(
        RunOptions {
            input_path: xlsx_one,
            mapping: mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(missing_fac.count(Status::Invalid), 1);
    assert_eq!(
        missing_fac.outcomes[0].msgs[0].code,
        MessageCode::RowPayloadInvalid
    );
    assert!(
        missing_fac.outcomes[0]
            .message()
            .contains("healthfacilitiesId")
    );

    // 2. Drifted search shape across 2 rows -> emits exactly 1 LOG_DRIFT + dumps search_response_row_2/3.json
    server.reset().await;
    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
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
    let drifted = run(
        RunOptions {
            input_path: xlsx_two,
            mapping,
            token: Zeroizing::new("t".into()),
            dry_run: true,
            limit: None,
            settings: s,
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks {
            on_log: Arc::new(move |ev| logs_cb.lock().unwrap().push(ev)),
            ..Callbacks::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(drifted.count(Status::NoPatient), 2);
    assert!((drifted.run_dir.join("search_response_row_2.json")).exists());
    assert!((drifted.run_dir.join("search_response_row_3.json")).exists());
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
async fn runner_update_fallback_facility_and_ledger_free() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let s = make_settings(&server.uri(), dir.path());

    let mapping = load_mapping(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
    )
    .unwrap();
    let xlsx = dir.path().join("upd.xlsx");
    write_update_xlsx(&xlsx, "2700020596A", 388261169, 75);

    // No profile saved and mapping.defaults lacks healthfacilitiesId -> falls back to detail's healthfacilitiesId!
    Mock::given(method("GET"))
        .and(path(format!("{}/388261169", records::DETAIL_PATH)))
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
        .and(path(records::UPDATE_PATH))
        .respond_with(move |req: &Request| {
            let v: Value = serde_json::from_slice(&req.body).unwrap();
            cap_clone.lock().unwrap().push(v);
            ResponseTemplate::new(200).set_body_json(json!({}))
        })
        .expect(2)
        .mount(&server)
        .await;

    let u1 = run_update(
        RunOptions {
            input_path: xlsx.clone(),
            mapping: mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(u1.updated(), 1);
    assert_eq!(u1.outcomes[0].record_id, Some(json!(388261169)));
    assert!(!s.ledger_file().unwrap().exists());

    // Second update runs again (ledger-free!)
    let u2 = run_update(
        RunOptions {
            input_path: xlsx,
            mapping,
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s,
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(u2.updated(), 1);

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
}

#[tokio::test]
async fn runner_delete_sends_exact_zero_byte_post_and_is_ledger_free() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let s = make_settings(&server.uri(), dir.path());

    let merged = load_mapping(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
    )
    .unwrap();
    let del_mapping = filter_for_delete(&merged).unwrap();
    let xlsx = dir.path().join("del.xlsx");
    write_delete_xlsx(&xlsx, &[("2700020596A", Some(388261169))]);

    Mock::given(method("GET"))
        .and(path(format!("{}/388261169", records::DETAIL_PATH)))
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
        .and(path(format!("{}/388261169", records::DELETE_PATH)))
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
    let dry = run_delete(
        RunOptions {
            input_path: xlsx.clone(),
            mapping: del_mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: true,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(dry.count(Status::DryRunOk), 1);
    let marker: Value =
        serde_json::from_str(&fs::read_to_string(dry.run_dir.join("payloads/row_2.json")).unwrap())
            .unwrap();
    assert_eq!(marker["action"], json!("delete"));
    assert_eq!(marker["medicalRecordId"], json!(388261169));

    // 2. Commit sends exact empty body POST (Content-Length: 0)
    let commit = run_delete(
        RunOptions {
            input_path: xlsx,
            mapping: del_mapping,
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(commit.deleted(), 1);
    assert_eq!(commit.outcomes[0].record_id, Some(json!(388261169)));
    assert_eq!(commit.outcomes[0].patient_id, Some(json!(372954970)));
    assert!(!s.ledger_file().unwrap().exists());

    let reqs = captured_reqs.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].0.is_empty(), "delete body must be 0 bytes");
    assert_eq!(reqs[0].1.as_deref(), Some("0"));
}

#[tokio::test]
async fn runner_cancellation_during_backoff_writes_partial_report_and_releases_lock() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let mut s = make_settings(&server.uri(), dir.path());
    s.backoff_base = 30.0;
    s.backoff_cap = 30.0;
    s.max_retries = 2;

    save_profile(
        &s,
        &ProfileData {
            display_name: "Clin".into(),
            username: "u_27084_x".into(),
            healthfacilities_id: Some("27084".into()),
            captured_at: 0.0,
        },
    )
    .unwrap();

    let mapping = load_mapping(&example_mapping_path(), None).unwrap();
    let xlsx = dir.path().join("cancel.xlsx");
    write_create_xlsx(&xlsx, &[("2700020596A", "17/06/2026")]);

    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "medicalIdentifierCode": "2700020596A"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(exams::CREATE_PATH))
        .respond_with(ResponseTemplate::new(503).insert_header("Retry-After", "30"))
        .expect(1)
        .mount(&server)
        .await;

    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_bg.cancel();
    });

    let t0 = Instant::now();
    let summary = run(
        RunOptions {
            input_path: xlsx,
            mapping,
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel,
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2));
    assert!(summary.aborted);
    assert!((summary.run_dir.join("results.csv")).exists());
    assert!((summary.run_dir.join("events.jsonl")).exists());
    assert!((summary.run_dir.join("results.xlsx")).exists());

    // Lock was released cleanly!
    let _lock = RunLock::acquire(&s.run_lock_file().unwrap()).unwrap();
    // Ledger persisted pending marker without panicking
    let led = Ledger::load(&s.ledger_file().unwrap()).unwrap();
    assert!(led.has_pending());
}

#[test]
fn token_expiry_warning_matches_python_parity() {
    let s = Settings {
        request_delay: 1.0,
        jitter: 0.3,
        ..Default::default()
    };
    assert_eq!(estimate_batch_seconds(10, &s), 10.0 * 2.0 * 1.95);

    let tok = make_jwt(Some(60));
    let warn = token_expiry_warning(&tok, 100, &s, Some(0.0)).unwrap();
    assert_eq!(warn.code, MessageCode::LogTokenShort);
    assert_eq!(warn.params.get("needed"), Some(&json!("6")));
    assert_eq!(warn.params.get("left"), Some(&json!("1")));
    assert!(render_en(&warn).contains("(~6 min needed, ~1 min left)"));

    assert!(token_expiry_warning("not-a-jwt", 100, &s, Some(0.0)).is_none());
    assert!(token_expiry_warning(&tok, 0, &s, Some(0.0)).is_none());
}

// ---------------------------------------------------------------------------
// 5. Report byte-for-byte parity
// ---------------------------------------------------------------------------

#[test]
fn report_matches_python_parity_fixtures_byte_for_byte() {
    let dir = tempdir().unwrap();
    let run_dir = report::new_run_dir(dir.path(), false).unwrap();
    assert!(
        run_dir
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("run-")
    );
    assert!(
        !run_dir
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("-dryrun")
    );

    let dry_dir = report::new_run_dir(dir.path(), true).unwrap();
    assert!(
        dry_dir
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("-dryrun")
    );

    let (pulse_lo, pulse_hi) = RANGES.iter().find(|(k, _)| *k == "pulse").unwrap().1;
    let outcomes = vec![
        RowOutcome {
            row_index: 2,
            identifier: Some("2700020596A".to_string()),
            status: Status::Created,
            patient_id: Some(json!(372_954_972)),
            record_id: Some(json!(9001)),
            msgs: vec![Msg::new(MessageCode::RowCreated).with("who", "Nguyễn Văn An")],
            warnings: Vec::new(),
            timestamp: "2026-06-17T08:31:00".to_string(),
        },
        RowOutcome {
            row_index: 3,
            identifier: Some("027148003240".to_string()),
            status: Status::PendingVerify,
            patient_id: None,
            record_id: None,
            msgs: vec![Msg::new(MessageCode::RowPendingVerify)],
            warnings: vec![
                Msg::new(MessageCode::CoerceRange)
                    .with("target", "pulse")
                    .with("value", 250)
                    .with("lo", pulse_lo as i64)
                    .with("hi", pulse_hi as i64),
            ],
            timestamp: "2026-06-17T08:31:01".to_string(),
        },
    ];

    report::write_report(&run_dir, &outcomes, false).unwrap();

    let expected_dir = parity_dir().join("sample_report");
    let actual_csv = fs::read(run_dir.join("results.csv")).unwrap();
    let expected_csv = fs::read(expected_dir.join("results.csv")).unwrap();
    assert_eq!(
        actual_csv, expected_csv,
        "results.csv must match byte-for-byte"
    );

    let actual_jsonl = fs::read(run_dir.join("events.jsonl")).unwrap();
    let expected_jsonl = fs::read(expected_dir.join("events.jsonl")).unwrap();
    assert_eq!(
        actual_jsonl, expected_jsonl,
        "events.jsonl must match byte-for-byte"
    );

    let mut wb = open_workbook_auto(run_dir.join("results.xlsx")).unwrap();
    assert_eq!(wb.sheet_names(), &["Results".to_string()]);
    let range = wb.worksheet_range("Results").unwrap();
    let rows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0][0], Data::String("row".into()));
    assert_eq!(rows[1][0], Data::Float(2.0));
    assert_eq!(rows[1][3], Data::Float(372_954_972.0));
    assert_eq!(rows[1][4], Data::Float(9001.0));
    assert_eq!(rows[2][2], Data::String("PENDING_VERIFY".into()));
}

// ---------------------------------------------------------------------------
// 6. Maintenance & Support Bundle
// ---------------------------------------------------------------------------

#[test]
fn maintenance_and_support_bundle_contracts() {
    let dir = tempdir().unwrap();
    let mut s = make_settings("https://api.test", dir.path());
    s.output_retention_days = 90;

    let out = s.output_dir().unwrap();
    let old_run = out.join("run-20250101-000000");
    let recent_run = out.join("run-20260601-000000");
    let non_run_dir = out.join("browser-profile");
    fs::create_dir_all(&old_run).unwrap();
    fs::create_dir_all(&recent_run).unwrap();
    fs::create_dir_all(&non_run_dir).unwrap();
    fs::write(old_run.join("results.xlsx"), b"x").unwrap();
    fs::write(old_run.join("events.jsonl"), b"{\"row\":1,\"old\":true}\n").unwrap();
    fs::write(
        recent_run.join("events.jsonl"),
        b"{\"row\":1,\"id\":\"PATIENT-123\"}\n",
    )
    .unwrap();
    fs::write(
        recent_run.join("search_response_row_2.json"),
        b"{\"pii\":\"secret\"}",
    )
    .unwrap();
    fs::create_dir_all(recent_run.join("payloads")).unwrap();
    fs::write(
        recent_run.join("payloads/row_2.json"),
        b"{\"pii\":\"payload\"}",
    )
    .unwrap();

    // Set mtimes: old_run = now - 100d, recent_run = now - 5d, non_run_dir = now - 500d
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let set_mtime = |p: &Path, age_days: u64| {
        let ts = SystemTime::now() - Duration::from_secs(age_days * 86_400);
        let f = File::open(p).unwrap();
        f.set_modified(ts).unwrap();
    };
    set_mtime(&old_run, 100);
    set_mtime(&recent_run, 5);
    set_mtime(&non_run_dir, 500);

    assert!(find_old_runs(&out, 0, Some(now)).is_empty());
    let old_found = find_old_runs(&out, 90, Some(now));
    assert_eq!(old_found, vec![old_run.clone()]);
    assert_eq!(purge_runs(&old_found), 1);
    assert!(!old_run.exists());
    assert!(recent_run.exists());
    assert!(non_run_dir.exists());

    // Support bundle security checks
    let jwt = make_jwt(Some(1_900_000_000));
    fs::create_dir_all(s.logs_dir().unwrap()).unwrap();
    fs::write(
        s.log_file().unwrap(),
        format!("DEBUG Bearer {jwt} password=topsecret phoneNumber=0976123456\n"),
    )
    .unwrap();
    fs::write(
        s.logs_dir().unwrap().join("hssk.log.1"),
        format!("old {jwt}\n"),
    )
    .unwrap();
    s.ensure_secrets_dir().unwrap();
    fs::write(s.token_file().unwrap(), "super-secret-token").unwrap();
    fs::write(s.profile_file().unwrap(), "{\"username\":\"u\"}").unwrap();
    fs::create_dir_all(s.config_dir().unwrap()).unwrap();
    fs::write(s.mapping_file().unwrap(), "col: field\n").unwrap();
    fs::write(s.update_overlay_file().unwrap(), "overlay: true\n").unwrap();

    let zip_default = dir.path().join("bundle_default.zip");
    build_support_bundle(&s, &zip_default, false, Some(json!({"language": "vi"}))).unwrap();

    let read_zip = |path: &Path| -> (Vec<String>, Vec<u8>) {
        let mut arch = ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut names = Vec::new();
        let mut blob = Vec::new();
        for i in 0..arch.len() {
            let mut f = arch.by_index(i).unwrap();
            names.push(f.name().unwrap().into_owned());
            f.read_to_end(&mut blob).unwrap();
        }
        (names, blob)
    };

    let (names, blob) = read_zip(&zip_default);
    let blob_str = String::from_utf8_lossy(&blob);
    assert!(names.contains(&"snapshot.json".to_string()));
    assert!(names.contains(&"logs/hssk.log".to_string()));
    assert!(names.contains(&"logs/hssk.log.1".to_string()));
    assert!(names.contains(&"config/mapping.yaml".to_string()));
    assert!(names.contains(&"config/mapping.update.yaml".to_string()));
    assert!(!names.iter().any(|n| n.contains("events.jsonl")));
    assert!(!names.iter().any(|n| n.contains("secret")
        || n.contains("token")
        || n.contains("payload")
        || n.contains("search_response")));
    assert!(!blob_str.contains(&jwt));
    assert!(!blob_str.contains("topsecret"));
    assert!(!blob_str.contains("0976123456"));
    assert!(!blob_str.contains("super-secret-token"));
    assert!(!blob_str.contains("PATIENT-123"));

    let zip_with_events = dir.path().join("bundle_events.zip");
    build_support_bundle(&s, &zip_with_events, true, None).unwrap();
    let (names_ev, blob_ev) = read_zip(&zip_with_events);
    assert!(names_ev.contains(&"events.jsonl".to_string()));
    assert!(String::from_utf8_lossy(&blob_ev).contains("PATIENT-123"));
}

// ---------------------------------------------------------------------------
// 7. Updater: SemVer, asset selection, fetch, fail-closed SHA-256 & redirects
// ---------------------------------------------------------------------------

#[tokio::test]
async fn updater_semver_fetch_and_fail_closed_download() {
    assert_eq!(parse_version("v1.4.0").unwrap().to_string(), "1.4.0");
    assert_eq!(parse_version("V2.0").unwrap().to_string(), "2.0.0");
    assert!(is_newer("v2.0.0", "2.0.0-alpha.1"));
    assert!(is_newer("2.0.0-alpha.2", "2.0.0-alpha.1"));
    assert!(!is_newer("2.0.0-alpha.1", "2.0.0"));
    assert!(is_newer("v1.4", "1.3.9"));
    assert!(!is_newer("v1.4", "1.4.0"));
    assert!(!is_newer("nightly", "2.0.0"));

    let payload = json!({
        "tag_name": "v2.0.0",
        "html_url": "https://github.com/haikbvn/hssk-tools/releases/tag/v2.0.0",
        "assets": [
            {
                "name": "HSSK-Tools-2.0.0-apple-silicon.dmg",
                "browser_download_url": "https://github.com/haikbvn/hssk-tools/releases/download/v2.0.0/arm.dmg",
                "size": 100,
                "digest": "sha256:abcd"
            },
            {
                "name": "HSSK-Tools-2.0.0-intel.dmg",
                "browser_download_url": "https://github.com/haikbvn/hssk-tools/releases/download/v2.0.0/intel.dmg",
                "size": 100,
                "digest": "sha256:ef01"
            },
            {
                "name": "HSSK-Tools-Setup-2.0.0.exe",
                "browser_download_url": "https://github.com/haikbvn/hssk-tools/releases/download/v2.0.0/win.exe",
                "size": 100,
                "digest": "sha256:2345"
            }
        ]
    });
    let parsed = extract_release_info(&payload).unwrap();
    assert_eq!(
        select_asset(&parsed.assets, "windows", "x86_64")
            .unwrap()
            .name,
        "HSSK-Tools-Setup-2.0.0.exe"
    );
    assert_eq!(
        select_asset(&parsed.assets, "macos", "x86_64")
            .unwrap()
            .name,
        "HSSK-Tools-2.0.0-intel.dmg"
    );
    assert_eq!(
        select_asset(&parsed.assets, "macos", "aarch64")
            .unwrap()
            .name,
        "HSSK-Tools-2.0.0-apple-silicon.dmg"
    );
    assert!(select_asset(&parsed.assets, "linux", "x86_64").is_none());

    // fetch_release_info against wiremock
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/releases/latest"))
        .and(header("accept", "application/vnd.github+json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(payload))
        .expect(1)
        .mount(&server)
        .await;
    let info = fetch_release_info(Some(&format!("{}/releases/latest", server.uri())))
        .await
        .unwrap();
    assert_eq!(info.tag, "v2.0.0");
    assert_eq!(info.assets.len(), 3);

    // download_asset tests
    let dir = tempdir().unwrap();
    let settings = make_settings(&server.uri(), dir.path());
    let content = vec![b'x'; 128 * 1024]; // 128 KiB (>1 chunk)
    let digest = sha256_hex(&content);

    // Pre-seed stale file in default updates_dir
    let updates = settings.data_dir().unwrap().join("updates");
    fs::create_dir_all(&updates).unwrap();
    let stale = updates.join("old.dmg");
    fs::write(&stale, b"stale").unwrap();

    Mock::given(method("GET"))
        .and(path("/dl/ok.dmg"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(content.clone()))
        .mount(&server)
        .await;

    let ok_asset = Asset {
        name: "app.dmg".into(),
        url: format!("{}/dl/ok.dmg", server.uri()),
        size: content.len() as u64,
        sha256: Some(digest.clone()),
    };
    let mut progress_calls = Vec::new();
    let downloaded = download_asset(
        &ok_asset,
        &settings,
        None,
        |d, t| progress_calls.push((d, t)),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(downloaded, updates.join("app.dmg"));
    assert_eq!(fs::read(&downloaded).unwrap(), content);
    assert!(!stale.exists());
    assert!(!updates.join("app.dmg.part").exists());
    assert!(!progress_calls.is_empty());

    // Fail closed when sha256 is missing
    let no_digest = Asset {
        sha256: None,
        ..ok_asset.clone()
    };
    let err_missing = download_asset(
        &no_digest,
        &settings,
        Some(dir.path()),
        |_, _| {},
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err_missing, UpdateDownloadError::MissingDigest));

    // Reject non-https remote and off-host URLs before any network request
    let bad_scheme = Asset {
        url: "http://github.com/haikbvn/hssk-tools/releases/download/v2/app.dmg".into(),
        ..ok_asset.clone()
    };
    assert!(matches!(
        download_asset(
            &bad_scheme,
            &settings,
            Some(dir.path()),
            |_, _| {},
            CancellationToken::new()
        )
        .await
        .unwrap_err(),
        UpdateDownloadError::DisallowedUrl(_)
    ));
    let bad_host = Asset {
        url: "https://evil.example.com/app.dmg".into(),
        ..ok_asset.clone()
    };
    assert!(matches!(
        download_asset(
            &bad_host,
            &settings,
            Some(dir.path()),
            |_, _| {},
            CancellationToken::new()
        )
        .await
        .unwrap_err(),
        UpdateDownloadError::DisallowedUrl(_)
    ));

    // SHA-256 mismatch cleans up .part
    let dest_sub = dir.path().join("sub");
    let bad_sha = Asset {
        sha256: Some("0".repeat(64)),
        ..ok_asset.clone()
    };
    assert!(matches!(
        download_asset(
            &bad_sha,
            &settings,
            Some(&dest_sub),
            |_, _| {},
            CancellationToken::new()
        )
        .await
        .unwrap_err(),
        UpdateDownloadError::ChecksumMismatch
    ));
    assert_eq!(fs::read_dir(&dest_sub).unwrap().count(), 0);

    // Size mismatch cleans up .part
    let bad_size = Asset {
        size: ok_asset.size + 1,
        ..ok_asset.clone()
    };
    assert!(matches!(
        download_asset(
            &bad_size,
            &settings,
            Some(&dest_sub),
            |_, _| {},
            CancellationToken::new()
        )
        .await
        .unwrap_err(),
        UpdateDownloadError::SizeMismatch { .. }
    ));
    assert_eq!(fs::read_dir(&dest_sub).unwrap().count(), 0);

    // Disallowed redirect host is stopped & rejected
    Mock::given(method("GET"))
        .and(path("/dl/redir"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", "https://evil.example.com/p.dmg"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let redir_asset = Asset {
        url: format!("{}/dl/redir", server.uri()),
        ..ok_asset.clone()
    };
    assert!(matches!(
        download_asset(
            &redir_asset,
            &settings,
            Some(&dest_sub),
            |_, _| {},
            CancellationToken::new()
        )
        .await
        .unwrap_err(),
        UpdateDownloadError::DisallowedRedirect(_)
    ));

    // Loopback-to-loopback redirect succeeds and verifies digest
    Mock::given(method("GET"))
        .and(path("/dl/redir_ok"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/dl/ok.dmg", server.uri()).as_str()),
        )
        .expect(1)
        .mount(&server)
        .await;
    let redir_ok_asset = Asset {
        url: format!("{}/dl/redir_ok", server.uri()),
        ..ok_asset.clone()
    };
    let redir_path = download_asset(
        &redir_ok_asset,
        &settings,
        Some(&dest_sub),
        |_, _| {},
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&redir_path).unwrap(), content);
    fs::remove_file(&redir_path).unwrap();

    // Too many redirects (>5) fails with TooManyRedirects
    Mock::given(method("GET"))
        .and(path("/dl/loop"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/dl/loop", server.uri()).as_str()),
        )
        .mount(&server)
        .await;
    let loop_asset = Asset {
        url: format!("{}/dl/loop", server.uri()),
        ..ok_asset.clone()
    };
    assert!(matches!(
        download_asset(
            &loop_asset,
            &settings,
            Some(&dest_sub),
            |_, _| {},
            CancellationToken::new()
        )
        .await
        .unwrap_err(),
        UpdateDownloadError::TooManyRedirects
    ));

    // Cancellation mid-stream leaves no .part or final file
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(matches!(
        download_asset(&ok_asset, &settings, Some(&dest_sub), |_, _| {}, cancel)
            .await
            .unwrap_err(),
        UpdateDownloadError::Cancelled
    ));
    assert_eq!(fs::read_dir(&dest_sub).unwrap().count(), 0);
}

#[tokio::test]
async fn runner_edge_cases_empty_search_no_record_id_update_missing_facility_and_delete_404() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let s = make_settings(&server.uri(), dir.path());

    // 1. Legitimate empty search emits 0 drift logs, saves search_response_row_2.json, respects limit=1
    let mapping = load_mapping(&example_mapping_path(), None).unwrap();
    let xlsx_two = dir.path().join("two.xlsx");
    write_create_xlsx(
        &xlsx_two,
        &[("2700020596A", "17/06/2026"), ("2700020597B", "17/06/2026")],
    );
    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"content": []}})))
        .expect(1)
        .mount(&server)
        .await;

    let logs: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();
    let res_empty = run(
        RunOptions {
            input_path: xlsx_two.clone(),
            mapping: mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: true,
            limit: Some(1),
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks {
            on_log: Arc::new(move |ev| logs_cb.lock().unwrap().push(ev)),
            ..Callbacks::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(res_empty.total, 1);
    assert_eq!(res_empty.count(Status::NoPatient), 1);
    assert!((res_empty.run_dir.join("search_response_row_2.json")).exists());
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
        &s,
        &ProfileData {
            display_name: "Clin".into(),
            username: "u_27084_x".into(),
            healthfacilities_id: Some("27084".into()),
            captured_at: 0.0,
        },
    )
    .unwrap();
    Mock::given(method("POST"))
        .and(path(patients::SEARCH_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 1, "medicalIdentifierCode": "2700020596A", "fullname": "An"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(exams::CREATE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;

    let logs2: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs2_cb = logs2.clone();
    let no_rid = run(
        RunOptions {
            input_path: xlsx_two,
            mapping,
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: Some(1),
            settings: s.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks {
            on_log: Arc::new(move |ev| logs2_cb.lock().unwrap().push(ev)),
            ..Callbacks::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(no_rid.created(), 1);
    assert!(no_rid.outcomes[0].record_id.is_none());
    assert!(
        no_rid.outcomes[0]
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

    // 3. run_update without facility ID anywhere -> INVALID (RowPayloadInvalid), zero update POSTs
    let dir2 = tempdir().unwrap();
    let s2 = make_settings(&server.uri(), dir2.path());
    server.reset().await;
    let upd_mapping = load_mapping(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
    )
    .unwrap();
    let upd_xlsx = dir2.path().join("upd.xlsx");
    write_update_xlsx(&upd_xlsx, "2700020596A", 388261169, 75);

    Mock::given(method("GET"))
        .and(path(format!("{}/388261169", records::DETAIL_PATH)))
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
        .and(path(records::UPDATE_PATH))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let upd_invalid = run_update(
        RunOptions {
            input_path: upd_xlsx,
            mapping: upd_mapping.clone(),
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s2.clone(),
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(upd_invalid.count(Status::Invalid), 1);
    assert_eq!(
        upd_invalid.outcomes[0].msgs[0].code,
        MessageCode::RowPayloadInvalid
    );

    // 4. run_delete: 404 on row 2 continues batch to row 3, blank recordId is INVALID
    server.reset().await;
    let del_mapping = filter_for_delete(&upd_mapping).unwrap();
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
        .and(path(format!("{}/111", records::DETAIL_PATH)))
        .respond_with(ResponseTemplate::new(404).set_body_string("gone"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/388261169", records::DETAIL_PATH)))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "medicalRecordInfo": {"patientId": 372954970}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{}/388261169", records::DELETE_PATH)))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;

    let del_res = run_delete(
        RunOptions {
            input_path: del_xlsx,
            mapping: del_mapping,
            token: Zeroizing::new("t".into()),
            dry_run: false,
            limit: None,
            settings: s2,
            ledger_override: None,
            retry_pending: false,
            cancel: CancellationToken::new(),
        },
        Callbacks::default(),
    )
    .await
    .unwrap();
    assert!(!del_res.aborted);
    assert_eq!(del_res.count(Status::Failed), 1);
    assert_eq!(del_res.deleted(), 1);
    assert_eq!(del_res.count(Status::Invalid), 1);
}
