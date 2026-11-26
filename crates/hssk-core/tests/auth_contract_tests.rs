use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use tempfile::tempdir;
use wiremock::matchers::{body_json, header, headers, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use hssk_core::auth::login::{
    AuthClient, Credentials, OtpCode, ProfileOutcome, mask_phone_defensively,
};
use hssk_core::auth::profile::{ProfileData, load_profile, parse_profile, save_profile};
use hssk_core::auth::token_store::{InMemorySecretStore, TokenData, TokenStore};
use hssk_core::config::{AuthHeaderProfile, Settings};
use hssk_core::errors::AuthError;

fn make_jwt(exp: Option<i64>) -> String {
    let hdr = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let payload_str = match exp {
        Some(ts) => json!({"sub": "user_42", "exp": ts}).to_string(),
        None => json!({"sub": "user_42"}).to_string(),
    };
    let pay = URL_SAFE_NO_PAD.encode(payload_str);
    format!("{hdr}.{pay}.sigpart1234")
}

fn test_settings(base_url: &str, dir: &tempfile::TempDir) -> Settings {
    let mut s = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    s.base_url = base_url.to_string();
    s.login_url = "https://hososuckhoe.com.vn".to_string();
    s.connect_timeout = 2.0;
    s.read_timeout = 2.0;
    s
}

#[tokio::test]
async fn signin_v2_happy_path_and_native_headers() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .and(headers(
            "accept",
            vec!["application/json", "text/plain", "*/*"],
        ))
        .and(header("content-type", "application/json"))
        .and(header("origin", "https://hososuckhoe.com.vn"))
        .and(header("referer", "https://hososuckhoe.com.vn/"))
        .and(header(
            "user-agent",
            format!("hssk-tools/{}", hssk_core::crate_version()).as_str(),
        ))
        .and(body_json(json!({"username": "u_01", "password": "cHc="})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": "0976xxxxxx",
            "message": "Thành công!"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let challenge = client
        .initiate_signin(&Credentials::new("u_01", "pw"))
        .await
        .unwrap();

    assert_eq!(challenge.masked_phone, "0976xxxxxx");
    assert_eq!(challenge.message, "Thành công!");
}

#[tokio::test]
async fn signin_v2_browser_header_profile_matches_browser_headers() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    let expected_platform = if cfg!(target_os = "windows") {
        "\"Windows\""
    } else {
        "\"macOS\""
    };
    let expected_ua_substr = if cfg!(target_os = "windows") {
        "Windows NT 10.0"
    } else {
        "Macintosh"
    };

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .and(header("sec-ch-ua-platform", expected_platform))
        .and(header("sec-ch-ua-mobile", "?0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": "0976xxxxxx",
            "message": "Thành công!"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut s = test_settings(&server.uri(), &dir);
    s.auth_header_profile = AuthHeaderProfile::Browser;
    let client = AuthClient::new(s).unwrap();
    let built_headers = client.build_headers().unwrap();
    assert!(
        built_headers["user-agent"]
            .to_str()
            .unwrap()
            .contains(expected_ua_substr)
    );
    let challenge = client
        .initiate_signin(&Credentials::new("u_01", "pw"))
        .await
        .unwrap();
    assert_eq!(challenge.masked_phone, "0976xxxxxx");
}

#[tokio::test]
async fn signin_v2_defensively_masks_unmasked_phone_and_classifies_uppercase_vietnamese() {
    assert_eq!(mask_phone_defensively("0976123456"), "097xxxxx56");
    assert_eq!(mask_phone_defensively("0976xxxxxx"), "0976xxxxxx");
    assert_eq!(mask_phone_defensively("097***456"), "097***456");
    assert_eq!(mask_phone_defensively("12345"), "***");
    assert_eq!(mask_phone_defensively("   "), "***");

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();

    // Unmasked phone in signin_v2 data gets masked defensively
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": "0976123456",
            "message": "OK"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let ch = client
        .initiate_signin(&Credentials::new("u_01", "pw"))
        .await
        .unwrap();
    assert_eq!(ch.masked_phone, "097xxxxx56");

    // Uppercase Vietnamese bad credentials (even with business code 500/422)
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 422,
            "data": null,
            "message": "TÀI KHOẢN HOẶC MẬT KHẨU KHÔNG ĐÚNG"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let err_creds = client
        .initiate_signin(&Credentials::new("u_01", "bad"))
        .await
        .unwrap_err();
    assert!(matches!(err_creds, AuthError::InvalidCredentials { .. }));

    // Uppercase Vietnamese expired OTP
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 400,
            "data": null,
            "message": "MÃ OTP ĐÃ HẾT HẠN"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let err_otp = client
        .verify_otp(&Credentials::new("u_01", "pw"), &OtpCode::new("123456"))
        .await
        .unwrap_err();
    assert!(matches!(err_otp, AuthError::OtpExpired { .. }));
}

#[tokio::test]
async fn signin_v2_invalid_credentials_from_http_401_and_envelope_error() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "code": 401,
            "message": "Sai tài khoản hoặc mật khẩu"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let err = client
        .initiate_signin(&Credentials::new("u", "bad"))
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::InvalidCredentials { .. }));

    // Now test HTTP 200 with business error code != 200
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 400,
            "data": null,
            "message": "Tài khoản không đúng"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let err2 = client
        .initiate_signin(&Credentials::new("u", "bad"))
        .await
        .unwrap_err();
    assert!(matches!(err2, AuthError::InvalidCredentials { .. }));
}

#[tokio::test]
async fn signin_v2_rate_limit_parses_retry_after_and_500_does_not_retry() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "45")
                .set_body_json(json!({"message": "Quá nhiều lần thử"})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let err = client
        .initiate_signin(&Credentials::new("u", "p"))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        AuthError::RateLimited {
            retry_after_secs: Some(45),
            message: "Quá nhiều lần thử".to_string(),
        }
    );

    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let err500 = client
        .initiate_signin(&Credentials::new("u", "p"))
        .await
        .unwrap_err();
    assert!(matches!(err500, AuthError::ChallengeFailed { .. }));
}

#[tokio::test]
async fn signin_v2_rejects_redirect_and_timeout_without_retry() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "https://evil.example"))
        .expect(1)
        .mount(&server)
        .await;

    let mut s = test_settings(&server.uri(), &dir);
    s.read_timeout = 0.25;
    let client = AuthClient::new(s).unwrap();

    let redir = client
        .initiate_signin(&Credentials::new("u", "p"))
        .await
        .unwrap_err();
    assert_eq!(redir, AuthError::UnexpectedRedirect { status: 302 });

    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(1)))
        .expect(1)
        .mount(&server)
        .await;

    let timed_out = client
        .initiate_signin(&Credentials::new("u", "p"))
        .await
        .unwrap_err();
    assert_eq!(timed_out, AuthError::Timeout);
}

#[test]
fn auth_client_refuses_non_https_non_loopback() {
    let dir = tempdir().unwrap();
    let mut s = test_settings("http://api.hososuckhoe.com.vn", &dir);
    s.base_url = "http://api.hososuckhoe.com.vn".to_string();
    let err = AuthClient::new(s).err().unwrap();
    assert!(matches!(err, AuthError::InsecureEndpoint { .. }));
}

#[tokio::test]
async fn check_otp_exact_payload_explicit_nulls_and_leading_zero_preserved() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let future_exp = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600) as i64;
    let jwt = make_jwt(Some(future_exp));

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .and(body_json(json!({
            "username": "u_01",
            "password": "cHc=",
            "phoneNumber": null,
            "otp": "012345",
            "captcha": null
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": {
                "access_token": jwt,
                "expires_in": 32400,
                "refresh_expires_in": 1800,
                "refresh_token": "ignored-refresh",
                "token_type": "Bearer",
                "session_state": "abc",
                "not_before_policy": 1700000000,
                "scope": "email profile"
            },
            "message": "OK"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let token = client
        .verify_otp(&Credentials::new("u_01", "pw"), &OtpCode::new("012345"))
        .await
        .unwrap();

    // jwt_exp (+3600s) is earlier than now + expires_in (+32400s), so min picks future_exp
    assert_eq!(token.exp, Some(future_exp));
}

#[tokio::test]
async fn check_otp_rejects_expired_bad_token_type_and_malformed_jwt() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let creds = Credentials::new("u_01", "pw");

    // Expired OTP envelope
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 400,
            "data": null,
            "message": "Mã OTP đã hết hạn"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let err = client
        .verify_otp(&creds, &OtpCode::new("123456"))
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::OtpExpired { .. }));

    // Unsupported token_type
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": {
                "access_token": make_jwt(None),
                "token_type": "MAC"
            },
            "message": "OK"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let err_type = client
        .verify_otp(&creds, &OtpCode::new("123456"))
        .await
        .unwrap_err();
    assert_eq!(
        err_type,
        AuthError::UnsupportedTokenType {
            got: "MAC".to_string()
        }
    );

    // Malformed JWT (not 3 segments)
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": {
                "access_token": "not-a-jwt",
                "token_type": "Bearer"
            },
            "message": "OK"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let err_jwt = client
        .verify_otp(&creds, &OtpCode::new("123456"))
        .await
        .unwrap_err();
    assert!(matches!(err_jwt, AuthError::MalformedResponse { .. }));
}

#[tokio::test]
async fn commit_session_hydrates_profile_and_account_switch_clears_stale_profile() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = test_settings(&server.uri(), &dir);
    let mem = InMemorySecretStore::new();
    let store = TokenStore::with_store(&settings, mem);
    let client = AuthClient::new(settings.clone()).unwrap();

    // First account login loads profile A
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Bệnh viện A",
                "username": "admin_1001_a"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let session_a = client
        .commit_authenticated_session(
            &store,
            TokenData::from_token(make_jwt(Some(9_999_999_999)), None),
        )
        .await
        .unwrap();
    match &session_a.profile {
        ProfileOutcome::Loaded(p) => assert_eq!(p.identity_label(), "Bệnh viện A (CSYT 1001)"),
        other => panic!("expected loaded profile, got {other:?}"),
    }
    assert!(settings.profile_file().unwrap().exists());

    // Switch to account B where profile endpoint fails (500): old profile A MUST be cleared!
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let session_b = client
        .commit_authenticated_session(
            &store,
            TokenData::from_token(make_jwt(Some(9_999_999_999)), None),
        )
        .await
        .unwrap();
    assert!(matches!(
        session_b.profile,
        ProfileOutcome::Unavailable { .. }
    ));
    assert!(
        !settings.profile_file().unwrap().exists(),
        "stale profile.json from account A must not remain after switching to account B"
    );
}

#[test]
fn profile_schema_writes_non_null_strings_and_reads_legacy_nulls() {
    let dir = tempdir().unwrap();
    let settings = test_settings("https://api.hososuckhoe.com.vn", &dir);

    // Unwrapped payload with missing fullname -> display_name is "" (never null in JSON)
    let p = parse_profile(&json!({"username": "bnh_27084_lienbao"})).unwrap();
    assert_eq!(p.display_name, "");
    assert_eq!(p.username, "bnh_27084_lienbao");
    assert_eq!(p.healthfacilities_id.as_deref(), Some("27084"));
    assert_eq!(p.identity_label(), "CSYT 27084");

    save_profile(&settings, &p).unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(settings.profile_file().unwrap()).unwrap())
            .unwrap();
    assert_eq!(saved["display_name"], json!(""));
    assert_eq!(saved["username"], json!("bnh_27084_lienbao"));

    // Earlier Rust scaffold could have written null for display_name/username -> still loads
    std::fs::write(
        settings.profile_file().unwrap(),
        r#"{"display_name":null,"username":null,"healthfacilities_id":"100","captured_at":1.0}"#,
    )
    .unwrap();
    let loaded: ProfileData = load_profile(&settings).unwrap();
    assert_eq!(loaded.display_name, "");
    assert_eq!(loaded.username, "");
    assert_eq!(loaded.identity_label(), "CSYT 100");
}

#[tokio::test]
async fn login_base64_encodes_password_once_across_signin_and_check_otp() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let expected_b64 = "UEBzcyt3MHJkPTEyMw==";
    let future_exp = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600) as i64;
    let jwt = make_jwt(Some(future_exp));

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .and(body_json(json!({
            "username": "u_01",
            "password": expected_b64
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": "0976xxxxxx",
            "message": "OK"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .and(body_json(json!({
            "username": "u_01",
            "password": expected_b64,
            "phoneNumber": null,
            "otp": "012345",
            "captcha": null
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": {
                "access_token": jwt,
                "expires_in": 3600,
                "token_type": "Bearer"
            },
            "message": "OK"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let creds = Credentials::new("u_01", "P@ss+w0rd=123");

    let challenge = client.initiate_signin(&creds).await.unwrap();
    assert_eq!(challenge.masked_phone, "0976xxxxxx");

    let token = client
        .verify_otp(&creds, &OtpCode::new("012345"))
        .await
        .unwrap();
    assert_eq!(token.exp, Some(future_exp));
}
