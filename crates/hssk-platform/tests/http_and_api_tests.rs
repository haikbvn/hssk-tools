use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use reqwest::header::{HeaderMap, HeaderValue, ORIGIN, REFERER, RETRY_AFTER, USER_AGENT};
use serde_json::{Value, json};
use tempfile::tempdir;
use wiremock::matchers::{body_json, header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use hssk_platform::CancellationToken;
use hssk_platform::api::client::ApiClient;
use hssk_platform::api::transport::{ApiTransport, DynTransport};
use hssk_platform::auth::ProfileData;
use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;
use hssk_platform::events::{LogEvent, MessageCode};
use hssk_platform::http::{
    AuthHeaderProfile, build_api_headers, build_auth_headers, parse_retry_after_secs,
};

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

fn make_settings(base_url: &str, tmp: &std::path::Path) -> Settings {
    let mut s = Settings::with_dirs(tmp.join("data"), tmp.join("cfg"));
    s.base_url = base_url.to_string();
    s.login_url = "https://hososuckhoe.com.vn".to_string();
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

#[test]
fn http_header_profile_wire_parity_and_retry_after_ceiling() {
    let dir = tempdir().unwrap();
    let mut settings = make_settings("https://api.hososuckhoe.com.vn", dir.path());

    // Native profile:
    // - Auth headers INCLUDE Origin + Referer
    // - API headers DO NOT include Origin + Referer
    settings.auth_header_profile = AuthHeaderProfile::Native;
    let auth_native = build_auth_headers(&settings).unwrap();
    assert_eq!(auth_native[ORIGIN], "https://hososuckhoe.com.vn");
    assert_eq!(auth_native[REFERER], "https://hososuckhoe.com.vn/");
    assert_eq!(
        auth_native[USER_AGENT].to_str().unwrap(),
        format!("hssk-tools/{}", hssk_platform::crate_version())
    );
    assert!(!auth_native.contains_key("sec-ch-ua"));

    let api_native = build_api_headers(&settings, "valid-token").unwrap();
    assert!(!api_native.contains_key(ORIGIN));
    assert!(!api_native.contains_key(REFERER));
    assert_eq!(
        api_native[USER_AGENT].to_str().unwrap(),
        format!("hssk-tools/{}", hssk_platform::crate_version())
    );
    assert!(!api_native.contains_key("sec-ch-ua"));

    // Browser profile:
    // - Both Auth and API headers include Origin + Referer + sec-ch-ua*
    settings.auth_header_profile = AuthHeaderProfile::Browser;
    let auth_browser = build_auth_headers(&settings).unwrap();
    assert_eq!(auth_browser[ORIGIN], "https://hososuckhoe.com.vn");
    assert_eq!(auth_browser[REFERER], "https://hososuckhoe.com.vn/");
    assert_eq!(auth_browser["sec-ch-ua-mobile"], "?0");
    assert!(auth_browser.contains_key("sec-ch-ua-platform"));

    let api_browser = build_api_headers(&settings, "valid-token").unwrap();
    assert_eq!(api_browser[ORIGIN], "https://hososuckhoe.com.vn");
    assert_eq!(api_browser[REFERER], "https://hososuckhoe.com.vn/");
    assert_eq!(api_browser["sec-ch-ua-mobile"], "?0");
    assert!(api_browser.contains_key("sec-ch-ua-platform"));

    // Upfront Bearer header validation rejects invalid control characters
    let invalid = ApiClient::new(
        "bad\ntoken",
        settings.clone(),
        CancellationToken::new(),
        None,
    );
    assert!(matches!(invalid, Err(HsskError::Http(_))));

    // Retry-After ceiling parsing
    let mut h = HeaderMap::new();
    h.insert(RETRY_AFTER, HeaderValue::from_static("45"));
    assert_eq!(parse_retry_after_secs(&h), Some(45));

    h.insert(RETRY_AFTER, HeaderValue::from_static("0.08"));
    assert_eq!(parse_retry_after_secs(&h), Some(1));

    h.insert(RETRY_AFTER, HeaderValue::from_static("0"));
    assert_eq!(parse_retry_after_secs(&h), Some(0));

    let future = SystemTime::now() + Duration::from_secs(2);
    let http_date = httpdate::fmt_http_date(future);
    h.insert(RETRY_AFTER, HeaderValue::from_str(&http_date).unwrap());
    let parsed_date = parse_retry_after_secs(&h).unwrap();
    assert!((1..=3).contains(&parsed_date));

    h.insert(RETRY_AFTER, HeaderValue::from_static("not-a-delay"));
    assert_eq!(parse_retry_after_secs(&h), None);
}

#[tokio::test]
async fn api_client_throttles_sequentially_and_omits_origin_in_native_mode() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/x"))
        .and(header("authorization", "Bearer tok-secret"))
        .and(header("accept", "*/*"))
        .and(header(
            "user-agent",
            format!("hssk-tools/{}", hssk_platform::crate_version()).as_str(),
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

    let received = server.received_requests().await.unwrap();
    for req in received {
        assert!(
            !req.headers.contains_key("origin"),
            "Native ApiClient must not send Origin header"
        );
        assert!(
            !req.headers.contains_key("referer"),
            "Native ApiClient must not send Referer header"
        );
    }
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
        s,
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
async fn api_client_circuit_breaker_backoff_status_ladder_and_cancel() {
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
    let mut client = ApiClient::new("tok", s, CancellationToken::new(), None).unwrap();
    let err403 = client.post("/bad", Some(&json!({}))).await.unwrap_err();
    match err403 {
        HsskError::ApiError { status, body, .. } => {
            assert_eq!(status, Some(403));
            assert_eq!(body.as_deref(), Some("forbidden"));
        }
        other => panic!("expected ApiError, got {other:?}"),
    }
    assert_eq!(client.consecutive_failures(), 0);

    // 2. 503 x2 exhausted retries -> opens circuit breaker (3rd call makes 0 HTTP requests)
    Mock::given(method("POST"))
        .and(path("/flaky"))
        .respond_with(ResponseTemplate::new(503))
        .expect(4)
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

    let err_breaker = client.post("/flaky", Some(&json!({}))).await.unwrap_err();
    assert!(matches!(err_breaker, HsskError::RateLimited(msg) if msg.contains("circuit breaker")));

    // 3. Exponential backoff when Retry-After is absent
    let mut s_backoff = make_settings(&server.uri(), dir.path());
    s_backoff.max_retries = 2;
    s_backoff.backoff_base = 0.05;
    s_backoff.backoff_cap = 0.2;
    let logs: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();
    Mock::given(method("POST"))
        .and(path("/exp"))
        .respond_with(SeqResponder(Arc::new(Mutex::new(vec![
            ResponseTemplate::new(502),
            ResponseTemplate::new(502),
            ResponseTemplate::new(200).set_body_json(json!({"recovered": true})),
        ]))))
        .expect(3)
        .mount(&server)
        .await;
    let mut c_backoff = ApiClient::new(
        "tok",
        s_backoff,
        CancellationToken::new(),
        Some(Arc::new(move |ev| logs_cb.lock().unwrap().push(ev))),
    )
    .unwrap();
    assert_eq!(
        c_backoff.post("/exp", Some(&json!({}))).await.unwrap(),
        json!({"recovered": true})
    );
    assert_eq!(logs.lock().unwrap().len(), 2);

    // 4. 401 resets consecutive_failures and returns AuthExpired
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

    // 5. Empty 200 body -> Null, invalid JSON 200 -> Value::String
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

    // 6. CancellationToken aborts backoff immediately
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

    // 7. Browser profile sends Origin/Referer/sec-ch-ua
    let mut s_browser = make_settings(&server.uri(), dir.path());
    s_browser.auth_header_profile = AuthHeaderProfile::Browser;
    s_browser.login_url = "https://hososuckhoe.com.vn".to_string();
    Mock::given(method("GET"))
        .and(path("/prof"))
        .and(header("origin", "https://hososuckhoe.com.vn"))
        .and(header("referer", "https://hososuckhoe.com.vn/"))
        .and(header("sec-ch-ua-mobile", "?0"))
        .and(header_exists("sec-ch-ua"))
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

#[tokio::test]
async fn dyn_transport_object_safe_methods_work_across_await() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("GET"))
        .and(path("/items"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": []})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/items"))
        .and(body_json(json!({"a": 1})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 1})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/items/1"))
        .and(body_json(json!({"a": 2})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 1, "a": 2})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/items/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"deleted": true})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/items/delete/1"))
        .and(header("content-length", "0"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let cancel = CancellationToken::new();
    let mut client = ApiClient::new(
        "tok",
        make_settings(&server.uri(), dir.path()),
        cancel.clone(),
        None,
    )
    .unwrap();

    async fn exercise(transport: DynTransport<'_>) {
        assert!(!transport.is_cancelled());
        let g = transport
            .get_json("/items", &[("page", "2".to_string())])
            .await
            .unwrap();
        assert_eq!(g, json!({"items": []}));

        let p = transport
            .post_json("/items", &json!({"a": 1}))
            .await
            .unwrap();
        assert_eq!(p, json!({"id": 1}));

        let u = transport
            .put_json("/items/1", &json!({"a": 2}))
            .await
            .unwrap();
        assert_eq!(u, json!({"id": 1, "a": 2}));

        let d = transport.delete_json("/items/1").await.unwrap();
        assert_eq!(d, json!({"deleted": true}));

        let pe = transport.post_empty("/items/delete/1").await.unwrap();
        assert_eq!(pe, Value::Null);
    }

    exercise(&mut client).await;
    cancel.cancel();
    assert!(ApiTransport::is_cancelled(&client));
}

#[tokio::test]
async fn post_multipart_text_sends_rfc7578_utf8_and_preserves_json_content_type() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/multipart"))
        .and(header("authorization", "Bearer tok-mp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"saved": true})))
        .expect(2)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/json"))
        .and(header("authorization", "Bearer tok-mp"))
        .and(header("content-type", "application/json"))
        .and(body_json(json!({"hello": "world"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"json": true})))
        .expect(1)
        .mount(&server)
        .await;

    let mut client = ApiClient::new(
        "tok-mp",
        make_settings(&server.uri(), dir.path()),
        CancellationToken::new(),
        None,
    )
    .unwrap();

    let dto_json = r#"{"fullname":"Nguyễn Văn Ánh","note":"Khám sức khoẻ định kỳ"}"#.to_string();
    let fields = [
        ("dto", dto_json.clone()),
        ("bad\r\n\"name", "giá trị".to_string()),
    ];
    let resp = client
        .post_multipart_text("/multipart", &fields)
        .await
        .unwrap();
    assert_eq!(resp, json!({"saved": true}));

    // Also verify DynTransport dispatch and subsequent JSON request Content-Type.
    let transport: DynTransport<'_> = &mut client;
    let resp2 = transport
        .post_multipart_text("/multipart", &[("dto", dto_json.clone())])
        .await
        .unwrap();
    assert_eq!(resp2, json!({"saved": true}));

    let json_resp = client
        .post("/json", Some(&json!({"hello": "world"})))
        .await
        .unwrap();
    assert_eq!(json_resp, json!({"json": true}));

    let received = server.received_requests().await.unwrap();
    let mp_req = &received[0];
    let ct = mp_req
        .headers
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    let boundary = ct
        .strip_prefix("multipart/form-data; boundary=")
        .expect("expected multipart/form-data; boundary=...");
    assert!(!boundary.is_empty());

    let expected_body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"dto\"\r\n\r\n{dto_json}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"badname\"\r\n\r\ngiá trị\r\n\
         --{boundary}--\r\n"
    );
    let body_str = std::str::from_utf8(&mp_req.body).expect("multipart body must be valid UTF-8");
    assert_eq!(body_str, expected_body);
    assert!(
        body_str.contains(&format!(
            "Content-Disposition: form-data; name=\"dto\"\r\n\r\n{dto_json}\r\n"
        )),
        "body missing expected dto part with UTF-8 Vietnamese diacritics"
    );
}

#[tokio::test]
async fn post_multipart_text_retries_429_and_503_with_identical_payload() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    let seq = SeqResponder(Arc::new(Mutex::new(vec![
        ResponseTemplate::new(429).insert_header("Retry-After", "0.01"),
        ResponseTemplate::new(503),
        ResponseTemplate::new(200).set_body_json(json!({"retried": true})),
    ])));

    Mock::given(method("POST"))
        .and(path("/multipart-retry"))
        .and(header("authorization", "Bearer tok-retry"))
        .respond_with(seq)
        .expect(3)
        .mount(&server)
        .await;

    let mut s = make_settings(&server.uri(), dir.path());
    s.max_retries = 2;
    let mut client = ApiClient::new("tok-retry", s, CancellationToken::new(), None).unwrap();

    let dto = r#"{"fullname":"Trần Thị Bích"}"#.to_string();
    let resp = client
        .post_multipart_text("/multipart-retry", &[("dto", dto.clone())])
        .await
        .unwrap();
    assert_eq!(resp, json!({"retried": true}));

    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 3);
    let first_ct = received[0].headers.get("content-type").unwrap();
    let first_body = &received[0].body;
    assert!(
        first_ct
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data; boundary=")
    );
    for req in &received[1..] {
        assert_eq!(req.headers.get("content-type").unwrap(), first_ct);
        assert_eq!(&req.body, first_body);
    }
}

#[tokio::test]
async fn post_multipart_text_aborts_immediately_on_401() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/multipart-auth"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;

    let mut s = make_settings(&server.uri(), dir.path());
    s.max_retries = 3;
    let mut client = ApiClient::new("expired-tok", s, CancellationToken::new(), None).unwrap();

    let err = client
        .post_multipart_text("/multipart-auth", &[("dto", "{}".to_string())])
        .await
        .unwrap_err();
    assert!(matches!(err, HsskError::AuthExpired(_)));
    assert_eq!(client.consecutive_failures(), 0);
}

#[tokio::test]
async fn api_client_with_profile_attaches_and_omits_context_headers() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    // 1. Full profile attaches HEALTH_FACILITY_ID, ROLE_TYPE, DOCTOR_ID, PER_DATA
    Mock::given(method("GET"))
        .and(path("/with-full-profile"))
        .and(header("HEALTH_FACILITY_ID", "27084"))
        .and(header("ROLE_TYPE", "3"))
        .and(header("DOCTOR_ID", "9182"))
        .and(header("PER_DATA", "27-259-0-0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": 1})))
        .expect(1)
        .mount(&server)
        .await;

    let full_profile = ProfileData {
        display_name: "Trạm Y tế".to_string(),
        username: "tyt_27084_u".to_string(),
        healthfacilities_id: Some("27084".to_string()),
        role_type: Some("3".to_string()),
        doctor_id: Some("9182".to_string()),
        province_id: Some("27".to_string()),
        district_id: Some("259".to_string()),
        ..Default::default()
    };

    let mut client = ApiClient::new(
        "tok",
        make_settings(&server.uri(), dir.path()),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_profile(Some(&full_profile));
    assert_eq!(
        client.get("/with-full-profile", None).await.unwrap(),
        json!({"ok": 1})
    );

    // 2. Minimal profile falls back to "0" for missing fields and omits PER_DATA
    Mock::given(method("GET"))
        .and(path("/with-minimal-profile"))
        .and(header("HEALTH_FACILITY_ID", "0"))
        .and(header("ROLE_TYPE", "0"))
        .and(header("DOCTOR_ID", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": 2})))
        .expect(1)
        .mount(&server)
        .await;

    let minimal_profile = ProfileData::default();
    let mut client_min = ApiClient::new(
        "tok",
        make_settings(&server.uri(), dir.path()),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_profile(Some(&minimal_profile));
    assert_eq!(
        client_min.get("/with-minimal-profile", None).await.unwrap(),
        json!({"ok": 2})
    );

    // 3. No profile (default or with_profile(None)) omits all four context headers
    Mock::given(method("GET"))
        .and(path("/without-profile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": 3})))
        .expect(2)
        .mount(&server)
        .await;

    let mut client_default = ApiClient::new(
        "tok",
        make_settings(&server.uri(), dir.path()),
        CancellationToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(
        client_default.get("/without-profile", None).await.unwrap(),
        json!({"ok": 3})
    );

    let mut client_cleared = client.with_profile(None);
    assert_eq!(
        client_cleared.get("/without-profile", None).await.unwrap(),
        json!({"ok": 3})
    );

    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 4);

    let min_req = &received[1];
    assert!(
        !min_req.headers.contains_key("per_data"),
        "PER_DATA must be omitted when all admin unit IDs are absent"
    );

    for no_prof_req in &received[2..] {
        for h in ["health_facility_id", "role_type", "doctor_id", "per_data"] {
            assert!(
                !no_prof_req.headers.contains_key(h),
                "header {h} must be absent when no profile is configured"
            );
        }
    }
}
