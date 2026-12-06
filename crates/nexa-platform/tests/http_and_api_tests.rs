use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use reqwest::header::{
    ACCEPT, HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, RETRY_AFTER, USER_AGENT,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use nexa_platform::CancellationToken;
use nexa_platform::api::client::ThrottledApiClient;
use nexa_platform::api::transport::{ApiTransport, DynTransport};
use nexa_platform::errors::NexaError;
use nexa_platform::events::{LogEvent, MessageCode};
use nexa_platform::http::{
    HeaderProfile, HttpThrottleConfig, insert_browser_fingerprint_headers,
    insert_origin_and_referer, parse_retry_after, parse_retry_after_secs,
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

fn fast_throttle() -> HttpThrottleConfig {
    HttpThrottleConfig {
        request_delay: 0.0,
        jitter: 0.0,
        max_retries: 2,
        backoff_base: 0.0,
        backoff_cap: 0.0,
        circuit_breaker_threshold: 3,
        connect_timeout: 2.0,
        read_timeout: 2.0,
    }
}

fn native_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(ACCEPT, HeaderValue::from_static("*/*"));
    h.insert(
        USER_AGENT,
        HeaderValue::from_str(&HeaderProfile::native_user_agent()).unwrap(),
    );
    h
}

fn browser_headers(origin: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(ACCEPT, HeaderValue::from_static("*/*"));
    insert_origin_and_referer(&mut h, origin);
    insert_browser_fingerprint_headers(&mut h);
    h
}

#[test]
fn header_profile_native_vs_browser_and_retry_after_parsing() {
    assert_eq!(
        HeaderProfile::from_env_str("browser"),
        HeaderProfile::Browser
    );
    assert_eq!(HeaderProfile::from_env_str("native"), HeaderProfile::Native);
    assert_eq!(
        HeaderProfile::from_env_str("unknown"),
        HeaderProfile::Native
    );
    assert_eq!(HeaderProfile::Native.as_str(), "native");
    assert_eq!(HeaderProfile::Browser.as_str(), "browser");

    let native = native_headers();
    assert!(!native.contains_key(ORIGIN));
    assert!(!native.contains_key(REFERER));
    assert_eq!(
        native[USER_AGENT].to_str().unwrap(),
        format!("nexa/{}", nexa_platform::crate_version())
    );
    assert!(!native.contains_key("sec-ch-ua"));

    let browser = browser_headers("https://portal.example.test");
    assert_eq!(browser[ORIGIN], "https://portal.example.test");
    assert_eq!(browser[REFERER], "https://portal.example.test/");
    assert_eq!(browser["sec-ch-ua-mobile"], "?0");
    assert!(browser.contains_key("sec-ch-ua-platform"));
    assert!(browser.contains_key("sec-ch-ua"));

    // Upfront auth header validation rejects invalid control characters
    let invalid = ThrottledApiClient::new(
        "https://portal.example.test",
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("bad\ntoken");
    assert!(matches!(invalid, Err(NexaError::Http(_))));

    // Retry-After parsing (raw f64 & ceiling u64)
    let mut h = HeaderMap::new();
    h.insert(RETRY_AFTER, HeaderValue::from_static("45"));
    assert_eq!(parse_retry_after(&h), Some(45.0));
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
    assert_eq!(parse_retry_after(&h), None);
    assert_eq!(parse_retry_after_secs(&h), None);
}

#[tokio::test]
async fn throttled_client_sequential_delay_sensitive_auth_and_context_headers() {
    let server = MockServer::start().await;
    let expected_ua = format!("nexa/{}", nexa_platform::crate_version());

    Mock::given(method("POST"))
        .and(path("/x"))
        .and(header("authorization", "Bearer tok-secret"))
        .and(header("accept", "*/*"))
        .and(header("user-agent", expected_ua.as_str()))
        .and(header("x-tenant-id", "tenant-42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(3)
        .mount(&server)
        .await;

    let mut throttle = fast_throttle();
    throttle.request_delay = 0.06;
    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        throttle,
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok-secret")
    .unwrap()
    .with_context_headers(vec![(
        HeaderName::from_static("x-tenant-id"),
        HeaderValue::from_static("tenant-42"),
    )]);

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
        assert!(!req.headers.contains_key("origin"));
        assert!(!req.headers.contains_key("referer"));
    }

    // Also verify custom auth header name (e.g. X-API-Key)
    Mock::given(method("GET"))
        .and(path("/custom-auth"))
        .and(header("x-api-key", "api-key-99"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"key": "ok"})))
        .expect(1)
        .mount(&server)
        .await;

    let mut custom_client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_auth_header(HeaderName::from_static("x-api-key"), "api-key-99")
    .unwrap();
    assert_eq!(
        custom_client.get("/custom-auth", None).await.unwrap(),
        json!({"key": "ok"})
    );
}

#[tokio::test]
async fn throttled_client_honors_numeric_and_http_date_retry_after_and_logs_retry() {
    let server = MockServer::start().await;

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

    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        Some(Arc::new(move |ev| logs_cb.lock().unwrap().push(ev))),
    )
    .unwrap()
    .with_bearer_token("tok")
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
async fn throttled_client_circuit_breaker_backoff_status_ladder_and_cancel() {
    let server = MockServer::start().await;

    let mut s = fast_throttle();
    s.max_retries = 1;
    s.circuit_breaker_threshold = 2;

    // 1. 403 -> ApiError, not retried, resets consecutive failures
    Mock::given(method("POST"))
        .and(path("/bad"))
        .respond_with(ResponseTemplate::new(403).set_body_string("forbidden"))
        .expect(1)
        .mount(&server)
        .await;
    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        s,
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok")
    .unwrap();
    let err403 = client.post("/bad", Some(&json!({}))).await.unwrap_err();
    match err403 {
        NexaError::ApiError { status, body, .. } => {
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
        NexaError::RateLimited(_)
    ));
    assert_eq!(client.consecutive_failures(), 1);
    assert!(matches!(
        client.post("/flaky", Some(&json!({}))).await.unwrap_err(),
        NexaError::RateLimited(_)
    ));
    assert_eq!(client.consecutive_failures(), 2);

    let err_breaker = client.post("/flaky", Some(&json!({}))).await.unwrap_err();
    assert!(matches!(err_breaker, NexaError::RateLimited(msg) if msg.contains("circuit breaker")));

    // 3. Exponential backoff when Retry-After is absent
    let mut s_backoff = fast_throttle();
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
    let mut c_backoff = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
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
    let mut s2 = fast_throttle();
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
    let mut c2 = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        s2,
        CancellationToken::new(),
        None,
    )
    .unwrap();
    assert!(matches!(
        c2.post("/fail", Some(&json!({}))).await.unwrap_err(),
        NexaError::RateLimited(_)
    ));
    assert_eq!(c2.consecutive_failures(), 1);
    assert!(matches!(
        c2.post("/auth", Some(&json!({}))).await.unwrap_err(),
        NexaError::AuthExpired(_)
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
    let mut s_cancel = fast_throttle();
    s_cancel.backoff_base = 30.0;
    s_cancel.backoff_cap = 30.0;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut c_cancel = ThrottledApiClient::new(
        server_cancel.uri(),
        native_headers(),
        s_cancel,
        cancel,
        None,
    )
    .unwrap();
    let t_cancel = Instant::now();
    let err = c_cancel.post("/slow", Some(&json!({}))).await.unwrap_err();
    assert!(matches!(err, NexaError::BatchCancelled));
    assert!(t_cancel.elapsed() < Duration::from_millis(500));

    // 7. Browser headers send Origin/Referer/sec-ch-ua
    Mock::given(method("GET"))
        .and(path("/prof"))
        .and(header("origin", "https://portal.example.test"))
        .and(header("referer", "https://portal.example.test/"))
        .and(header("sec-ch-ua-mobile", "?0"))
        .and(header_exists("sec-ch-ua"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": 1})))
        .expect(1)
        .mount(&server)
        .await;
    let mut c_browser = ThrottledApiClient::new(
        server.uri(),
        browser_headers("https://portal.example.test"),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(
        c_browser.get("/prof", None).await.unwrap(),
        json!({"ok": 1})
    );
}

#[tokio::test]
async fn dyn_transport_object_safe_methods_work_across_await() {
    let server = MockServer::start().await;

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
    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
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
async fn post_multipart_text_uses_nexa_boundary_utf8_and_preserves_json_content_type() {
    let server = MockServer::start().await;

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

    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok-mp")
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
    assert!(boundary.starts_with("----NexaFormBoundary"));

    let expected_body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"dto\"\r\n\r\n{dto_json}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"badname\"\r\n\r\ngiá trị\r\n\
         --{boundary}--\r\n"
    );
    let body_str = std::str::from_utf8(&mp_req.body).expect("multipart body must be valid UTF-8");
    assert_eq!(body_str, expected_body);
}

#[tokio::test]
async fn post_multipart_text_retries_429_and_503_with_identical_payload() {
    let server = MockServer::start().await;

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

    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok-retry")
    .unwrap();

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
            .starts_with("multipart/form-data; boundary=----NexaFormBoundary")
    );
    for req in &received[1..] {
        assert_eq!(req.headers.get("content-type").unwrap(), first_ct);
        assert_eq!(&req.body, first_body);
    }
}

#[tokio::test]
async fn post_multipart_text_aborts_immediately_on_401() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/multipart-auth"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;

    let mut s = fast_throttle();
    s.max_retries = 3;
    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        s,
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("expired-tok")
    .unwrap();

    let err = client
        .post_multipart_text("/multipart-auth", &[("dto", "{}".to_string())])
        .await
        .unwrap_err();
    assert!(matches!(err, NexaError::AuthExpired(_)));
    assert_eq!(client.consecutive_failures(), 0);
}

#[tokio::test]
async fn post_multipart_text_once_does_not_retry_on_502_or_body_read_error() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/create-once"))
        .respond_with(ResponseTemplate::new(502))
        .expect(1)
        .mount(&server)
        .await;

    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok")
    .unwrap();

    let err_502 = client
        .post_multipart_text_once("/create-once", &[("dto", "{}".to_string())])
        .await
        .unwrap_err();
    assert!(matches!(err_502, NexaError::UncertainOutcome { .. }));
    assert_eq!(client.consecutive_failures(), 1);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    // Simulate HTTP 200 whose response body is truncated mid-stream -> resp.text() error, 0 retries.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();
    let accept_task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        hits_srv.fetch_add(1, Ordering::SeqCst);
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf).await;
        let _ = sock
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{\"partial\":")
            .await;
        let _ = sock.shutdown().await;
    });

    let mut body_err_client = ThrottledApiClient::new(
        format!("http://{addr}"),
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok")
    .unwrap();

    let err_body = body_err_client
        .post_multipart_text_once("/create-body-eof", &[("dto", "{}".to_string())])
        .await
        .unwrap_err();
    accept_task.await.unwrap();
    assert!(matches!(err_body, NexaError::UncertainOutcome { .. }));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(body_err_client.consecutive_failures(), 1);

    // Simulate post-connect read timeout before response headers -> req.send() error (!is_connect), 0 retries.
    let slow_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let slow_addr = slow_listener.local_addr().unwrap();
    let slow_hits = Arc::new(AtomicUsize::new(0));
    let slow_hits_srv = slow_hits.clone();
    let slow_task = tokio::spawn(async move {
        let (mut sock, _) = slow_listener.accept().await.unwrap();
        slow_hits_srv.fetch_add(1, Ordering::SeqCst);
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    });

    let mut slow_throttle = fast_throttle();
    slow_throttle.read_timeout = 0.05;
    let mut timeout_client = ThrottledApiClient::new(
        format!("http://{slow_addr}"),
        native_headers(),
        slow_throttle,
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok")
    .unwrap();

    let err_timeout = timeout_client
        .post_multipart_text_once("/create-timeout", &[("dto", "{}".to_string())])
        .await
        .unwrap_err();
    slow_task.await.unwrap();
    assert!(matches!(err_timeout, NexaError::UncertainOutcome { .. }));
    assert_eq!(slow_hits.load(Ordering::SeqCst), 1);
    assert_eq!(timeout_client.consecutive_failures(), 1);
}

#[tokio::test]
async fn post_multipart_text_once_retries_on_429_and_idempotent_post_json_retries_on_502() {
    let server = MockServer::start().await;

    let seq_once = SeqResponder(Arc::new(Mutex::new(vec![
        ResponseTemplate::new(429).insert_header("Retry-After", "0.01"),
        ResponseTemplate::new(200).set_body_json(json!({"created": true})),
    ])));
    Mock::given(method("POST"))
        .and(path("/create-429"))
        .respond_with(seq_once)
        .expect(2)
        .mount(&server)
        .await;

    let seq_search = SeqResponder(Arc::new(Mutex::new(vec![
        ResponseTemplate::new(502),
        ResponseTemplate::new(200).set_body_json(json!({"items": []})),
    ])));
    Mock::given(method("POST"))
        .and(path("/search-502"))
        .respond_with(seq_search)
        .expect(2)
        .mount(&server)
        .await;

    let mut client = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_bearer_token("tok")
    .unwrap();

    let dyn_t: DynTransport<'_> = &mut client;
    let create_ok = dyn_t
        .post_multipart_text_once("/create-429", &[("dto", "{}".to_string())])
        .await
        .unwrap();
    assert_eq!(create_ok, json!({"created": true}));

    let search_ok = dyn_t.post_json("/search-502", &json!({})).await.unwrap();
    assert_eq!(search_ok, json!({"items": []}));
    assert_eq!(client.consecutive_failures(), 0);
}

#[tokio::test]
async fn throttled_client_clamps_extreme_retry_after_and_guards_non_finite_throttle() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/huge-retry-after"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "1e20"))
        .expect(2)
        .mount(&server)
        .await;

    // 1. Default clamp floor (300.0s when backoff_cap <= 300.0)
    let cancel1 = CancellationToken::new();
    let cancel1_cb = cancel1.clone();
    let logs1: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs1_cb = logs1.clone();
    let mut client1 = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        fast_throttle(),
        cancel1,
        Some(Arc::new(move |ev| {
            logs1_cb.lock().unwrap().push(ev);
            cancel1_cb.cancel();
        })),
    )
    .unwrap();

    let t0 = Instant::now();
    let err1 = client1
        .post("/huge-retry-after", Some(&json!({})))
        .await
        .unwrap_err();
    assert!(matches!(err1, NexaError::BatchCancelled));
    assert!(t0.elapsed() < Duration::from_millis(500));
    {
        let captured = logs1.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].code, Some(MessageCode::LogRetry));
        assert_eq!(captured[0].params.get("delay"), Some(&json!("300.0")));
    }

    // 2. Higher backoff_cap (450.0s) raises the Retry-After clamp ceiling accordingly
    let cancel2 = CancellationToken::new();
    let cancel2_cb = cancel2.clone();
    let logs2: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs2_cb = logs2.clone();
    let mut high_cap = fast_throttle();
    high_cap.backoff_cap = 450.0;
    let mut client2 = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        high_cap,
        cancel2,
        Some(Arc::new(move |ev| {
            logs2_cb.lock().unwrap().push(ev);
            cancel2_cb.cancel();
        })),
    )
    .unwrap();

    let err2 = client2
        .post("/huge-retry-after", Some(&json!({})))
        .await
        .unwrap_err();
    assert!(matches!(err2, NexaError::BatchCancelled));
    {
        let captured = logs2.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].params.get("delay"), Some(&json!("450.0")));
    }

    // 3. Non-finite/negative throttle parameters must never panic during throttle or backoff
    Mock::given(method("POST"))
        .and(path("/nan-throttle"))
        .respond_with(SeqResponder(Arc::new(Mutex::new(vec![
            ResponseTemplate::new(503),
            ResponseTemplate::new(200).set_body_json(json!({"ok": true})),
        ]))))
        .expect(2)
        .mount(&server)
        .await;

    let bad_throttle = HttpThrottleConfig {
        request_delay: f64::NAN,
        jitter: f64::INFINITY,
        max_retries: 1,
        backoff_base: f64::NAN,
        backoff_cap: 0.0,
        circuit_breaker_threshold: 3,
        connect_timeout: f64::NAN,
        read_timeout: f64::NEG_INFINITY,
    };
    let mut client3 = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        bad_throttle,
        CancellationToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(
        client3
            .post("/nan-throttle", Some(&json!({})))
            .await
            .unwrap(),
        json!({"ok": true})
    );

    // Non-finite backoff_cap falls back safely and cancels cleanly without panicking
    Mock::given(method("POST"))
        .and(path("/inf-cap"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let inf_cap_throttle = HttpThrottleConfig {
        request_delay: f64::NAN,
        jitter: -0.5,
        max_retries: 1,
        backoff_base: f64::INFINITY,
        backoff_cap: f64::NEG_INFINITY,
        circuit_breaker_threshold: 3,
        connect_timeout: -2.0,
        read_timeout: f64::NAN,
    };
    let cancel3 = CancellationToken::new();
    let cancel3_cb = cancel3.clone();
    let mut client4 = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        inf_cap_throttle,
        cancel3,
        Some(Arc::new(move |_| {
            cancel3_cb.cancel();
        })),
    )
    .unwrap();
    let res4 = client4.post("/inf-cap", Some(&json!({}))).await;
    assert!(matches!(res4, Err(NexaError::BatchCancelled)));

    // Negative jitter / NaN request_delay on 200 OK completes cleanly
    Mock::given(method("GET"))
        .and(path("/nan-ok"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": "clean"})))
        .expect(1)
        .mount(&server)
        .await;
    let mut client5 = ThrottledApiClient::new(
        server.uri(),
        native_headers(),
        HttpThrottleConfig {
            request_delay: f64::NAN,
            jitter: -0.5,
            max_retries: 0,
            ..fast_throttle()
        },
        CancellationToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(
        client5.get("/nan-ok", None).await.unwrap(),
        json!({"ok": "clean"})
    );
}
