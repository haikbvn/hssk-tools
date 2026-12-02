use std::fs;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use tempfile::tempdir;
use wiremock::matchers::{body_json, header, headers, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zeroize::Zeroize;

use hssk_platform::auth::login::{
    AuthClient, Credentials, OtpCode, ProfileOutcome, SigninOutcome, mask_phone_defensively,
};
use hssk_platform::auth::profile::{
    ProfileData, extract_facility_id, load_profile, parse_profile, save_profile,
};
use hssk_platform::auth::token_store::{
    InMemorySecretStore, KR_SERVICE, KR_USER, TokenData, TokenStore, decode_exp, mask,
};
use hssk_platform::config::{AuthHeaderProfile, Settings};
use hssk_platform::errors::AuthError;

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
async fn signin_v2_happy_path_and_native_headers_with_origin_referer() {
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
            format!("hssk-tools/{}", hssk_platform::crate_version()).as_str(),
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
        .and(header("origin", "https://hososuckhoe.com.vn"))
        .and(header("referer", "https://hososuckhoe.com.vn/"))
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

#[tokio::test]
async fn signin_v2_defensively_masks_phone_and_handles_rate_limit_redirect_timeout() {
    assert_eq!(mask_phone_defensively("0976123456"), "097xxxxx56");
    assert_eq!(mask_phone_defensively("0976xxxxxx"), "0976xxxxxx");
    assert_eq!(mask_phone_defensively("097***456"), "097***456");
    assert_eq!(mask_phone_defensively("12345"), "***");
    assert_eq!(mask_phone_defensively("   "), "***");

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "44.2")
                .set_body_json(json!({"message": "Quá nhiều lần thử"})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let mut s = test_settings(&server.uri(), &dir);
    s.read_timeout = 0.25;
    let client = AuthClient::new(s).unwrap();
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
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "https://evil.example"))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client
            .initiate_signin(&Credentials::new("u", "p"))
            .await
            .unwrap_err(),
        AuthError::UnexpectedRedirect { status: 302 }
    );

    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(1)))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client
            .initiate_signin(&Credentials::new("u", "p"))
            .await
            .unwrap_err(),
        AuthError::Timeout
    );
}

#[test]
fn credentials_and_otp_zeroize_and_redact_debug() {
    let mut creds = Credentials::new("user_1", "super_secret_pw");
    let mut otp = OtpCode::new("007890");
    assert_eq!(otp.as_str(), "007890");

    let creds_dbg = format!("{creds:?}");
    let otp_dbg = format!("{otp:?}");
    assert!(!creds_dbg.contains("super_secret_pw"));
    assert!(creds_dbg.contains("<redacted>"));
    assert!(!otp_dbg.contains("007890"));
    assert!(otp_dbg.contains("<redacted>"));

    creds.zeroize();
    otp.zeroize();
    assert!(creds.username.is_empty());
    assert!(creds.password.is_empty());
    assert!(otp.as_str().is_empty());
}

#[tokio::test]
async fn commit_session_hydrates_profile_and_account_switch_clears_stale_profile() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = test_settings(&server.uri(), &dir);
    let mem = InMemorySecretStore::new();
    let store = TokenStore::with_store(&settings, mem);
    let client = AuthClient::new(settings.clone()).unwrap();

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

    // Switch to account B where profile endpoint fails (500): old profile A MUST be cleared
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
    assert!(!settings.profile_file().unwrap().exists());
}

#[test]
fn token_store_round_trip_fallback_and_profile_parsing() {
    let dir = tempdir().unwrap();
    let mut settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mem = InMemorySecretStore::new();
    let store = TokenStore::with_store(&settings, mem);

    let td = TokenData::from_token(make_jwt(Some(4_000_000_000)), None);
    store.save_token(&td).unwrap();
    assert!(store.store().snapshot(KR_SERVICE, KR_USER).is_some());
    assert!(!settings.token_file().unwrap().exists());
    assert_eq!(store.load_token().unwrap().token, td.token);

    store.clear_token().unwrap();
    assert!(store.load_token().is_none());

    // Legacy file migration to keyring
    let legacy_path = settings.token_file().unwrap();
    fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    fs::write(&legacy_path, serde_json::to_string(&td).unwrap()).unwrap();
    let migrated = store.load_token().unwrap();
    assert_eq!(migrated.token, td.token);
    assert!(!legacy_path.exists());

    // File fallback when keyring write fails
    let mem_fail = InMemorySecretStore::new();
    mem_fail.set_fail_writes(true);
    let store_fail = TokenStore::with_store(&settings, mem_fail);
    store_fail.save_token(&td).unwrap();
    assert!(settings.token_file().unwrap().exists());

    // Both keyring and file fail -> PersistenceFailed
    let blocker = dir.path().join("not-a-dir");
    fs::write(&blocker, b"x").unwrap();
    settings.secrets_dir_override = Some(blocker);
    let mem_fail2 = InMemorySecretStore::new();
    mem_fail2.set_fail_writes(true);
    let store_fail2 = TokenStore::with_store(&settings, mem_fail2);
    assert!(matches!(
        store_fail2.save_token(&td),
        Err(AuthError::PersistenceFailed { .. })
    ));

    // Profile helpers & token masking/exp
    assert_eq!(
        extract_facility_id("admin_20045_hssk").as_deref(),
        Some("20045")
    );
    assert_eq!(mask("short"), "***");
    assert_eq!(mask("abcdef123456wxyz"), "abcdef…wxyz");

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let jwt = make_jwt(Some(now + 600));
    assert_eq!(decode_exp(&jwt), Some(now + 600));
    assert!(TokenData::from_token(jwt, None).is_valid(120));

    let dir2 = tempdir().unwrap();
    let s2 = Settings::with_dirs(dir2.path().join("data"), dir2.path().join("cfg"));
    let p = parse_profile(&json!({"username": "bnh_27084_lienbao"})).unwrap();
    save_profile(&s2, &p).unwrap();
    let loaded: ProfileData = load_profile(&s2).unwrap();
    assert_eq!(loaded.identity_label(), "CSYT 27084");
}

#[tokio::test]
async fn initiate_signin_outcome_handles_200_otp_and_202_direct_token() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let creds = Credentials::new("u_01", "pw");

    // 1. code == 200 -> OtpRequired
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": "0976xxxxxx",
            "message": "OTP sent"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let outcome = client.initiate_signin_outcome(&creds).await.unwrap();
    match outcome {
        SigninOutcome::OtpRequired(ch) => {
            assert_eq!(ch.masked_phone, "0976xxxxxx");
            assert_eq!(ch.message, "OTP sent");
        }
        other => panic!("expected OtpRequired, got {other:?}"),
    }

    // 2. code == 202 -> Authenticated(token), respecting min(jwt_exp, ttl_exp) and case-insensitive Bearer
    server.reset().await;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let jwt = make_jwt(Some(now + 7200));
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 202,
            "data": {
                "access_token": jwt,
                "expires_in": 600,
                "token_type": "bearer"
            },
            "message": "Direct login"
        })))
        .expect(2)
        .mount(&server)
        .await;

    let outcome = client.initiate_signin_outcome(&creds).await.unwrap();
    match outcome {
        SigninOutcome::Authenticated(tok) => {
            assert_eq!(tok.token, jwt);
            let exp = tok.exp.expect("effective exp");
            assert!(exp <= now + 605 && exp >= now + 595);
        }
        other => panic!("expected Authenticated, got {other:?}"),
    }

    // Backwards-compatible initiate_signin returns MalformedResponse when 202 skips OTP
    let compat_err = client.initiate_signin(&creds).await.unwrap_err();
    assert!(matches!(compat_err, AuthError::MalformedResponse { .. }));
}

#[tokio::test]
async fn resend_otp_handles_success_rate_limit_cooldown_credentials_and_redirect() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let client = AuthClient::new(test_settings(&server.uri(), &dir)).unwrap();
    let creds = Credentials::new("u_01", "P@ss+w0rd=123");
    let expected_b64 = "UEBzcyt3MHJkPTEyMw==";

    // Empty credentials rejected before network call
    assert!(matches!(
        client.resend_otp(&Credentials::new("  ", "pw")).await,
        Err(AuthError::InvalidCredentials { .. })
    ));

    // 1. Happy path (code == 200)
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .and(body_json(json!({
            "username": "u_01",
            "password": expected_b64,
            "phoneNumber": null,
            "otp": null,
            "captcha": null
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": null,
            "message": "Thành công!"
        })))
        .expect(1)
        .mount(&server)
        .await;
    client.resend_otp(&creds).await.unwrap();

    // 2. HTTP 429 + Retry-After
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "89.1")
                .set_body_json(json!({"message": "Vui lòng đợi 90s"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client.resend_otp(&creds).await.unwrap_err(),
        AuthError::RateLimited {
            retry_after_secs: Some(90),
            message: "Vui lòng đợi 90s".to_string(),
        }
    );

    // 3. Envelope code == 429
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 429,
            "message": "Quá nhiều yêu cầu"
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client.resend_otp(&creds).await.unwrap_err(),
        AuthError::RateLimited {
            retry_after_secs: None,
            message: "Quá nhiều yêu cầu".to_string(),
        }
    );

    // 4. Non-200 envelope with cooldown/90s wait message -> RateLimited
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 400,
            "message": "Vui lòng đợi 90 giây trước khi gửi lại"
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert!(matches!(
        client.resend_otp(&creds).await.unwrap_err(),
        AuthError::RateLimited { .. }
    ));

    // 5. Generic non-200 envelope -> ChallengeFailed
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 500,
            "message": "SMS gateway error"
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client.resend_otp(&creds).await.unwrap_err(),
        AuthError::ChallengeFailed {
            message: "SMS gateway error".to_string(),
        }
    );

    // 6. HTTP 401 -> InvalidCredentials
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({"message": "Sai mật khẩu"})))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client.resend_otp(&creds).await.unwrap_err(),
        AuthError::InvalidCredentials {
            message: "Sai mật khẩu".to_string(),
        }
    );

    // 7. Redirect -> UnexpectedRedirect
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "https://evil.example"))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client.resend_otp(&creds).await.unwrap_err(),
        AuthError::UnexpectedRedirect { status: 302 }
    );
}

#[test]
fn parse_profile_extended_fields_precedence_per_data_and_legacy_compat() {
    // 1. data.healthfacilitiesId (string or integer, non-empty, not "0") takes precedence over username regex
    let p1 = parse_profile(&json!({
        "data": {
            "fullname": "Bệnh viện B",
            "username": "admin_1001_u",
            "healthfacilitiesId": 99001,
            "roleType": 2,
            "doctorId": " 4567 ",
            "provinceId": "27",
            "districtId": 259,
            "wardId": "",
            "villageId": null
        }
    }))
    .unwrap();
    assert_eq!(p1.healthfacilities_id.as_deref(), Some("99001"));
    assert_eq!(p1.role_type.as_deref(), Some("2"));
    assert_eq!(p1.doctor_id.as_deref(), Some("4567"));
    assert_eq!(p1.province_id.as_deref(), Some("27"));
    assert_eq!(p1.district_id.as_deref(), Some("259"));
    assert_eq!(p1.ward_id, None);
    assert_eq!(p1.village_id, None);
    assert_eq!(p1.per_data_header().as_deref(), Some("27-259-0-0"));

    // 2. Fallback to username regex when healthfacilitiesId is "0", 0, blank, or missing
    for ignored in [json!("0"), json!(0), json!("  "), json!(null)] {
        let p = parse_profile(&json!({
            "data": {
                "fullname": "Trạm Y tế",
                "username": "tyt_27084_admin",
                "healthfacilitiesId": ignored
            }
        }))
        .unwrap();
        assert_eq!(p.healthfacilities_id.as_deref(), Some("27084"));
        assert_eq!(p.per_data_header(), None);
    }

    // 3. per_data_header returns None when all 4 admin fields are None/empty
    let empty_geo = ProfileData::default();
    assert_eq!(empty_geo.per_data_header(), None);

    // 4. Backwards compatibility with legacy profile.json lacking the new fields
    let legacy_json = json!({
        "display_name": "Bệnh viện A",
        "username": "admin_1001_a",
        "healthfacilities_id": "1001",
        "captured_at": 1700000000.0
    });
    let deserialized: ProfileData = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(deserialized.display_name, "Bệnh viện A");
    assert_eq!(deserialized.healthfacilities_id.as_deref(), Some("1001"));
    assert_eq!(deserialized.role_type, None);
    assert_eq!(deserialized.doctor_id, None);
    assert_eq!(deserialized.province_id, None);
    assert_eq!(deserialized.district_id, None);
    assert_eq!(deserialized.ward_id, None);
    assert_eq!(deserialized.village_id, None);
}
