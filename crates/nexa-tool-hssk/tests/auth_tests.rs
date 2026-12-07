use std::fs;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::header::{ORIGIN, REFERER, USER_AGENT};
use serde_json::json;
use tempfile::tempdir;
use wiremock::matchers::{body_json, header, header_exists, headers, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zeroize::Zeroize;

use nexa_platform::CancellationToken;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::{AuthError, NexaError};
use nexa_platform::http::HeaderProfile;
use nexa_platform::secrets::{
    Credentials, InMemorySecretStore, KR_SERVICE, OtpCode, ProviderSecretVault, SecretStore,
    TokenData, decode_exp, mask,
};
use nexa_platform::storage::SqliteStore;
use nexa_sdk::{NexaTool, ToolContext};

use nexa_tool_hssk::api::client::{HsskApiClient, build_api_headers};
use nexa_tool_hssk::auth::login::{
    HsskAuthClient, ProfileOutcome, SigninOutcome, build_auth_headers, mask_phone_defensively,
};
use nexa_tool_hssk::auth::profile::{
    ProfileData, extract_facility_id, fetch_profile, load_profile, parse_profile, save_profile,
};
use nexa_tool_hssk::auth::{HSSK_PROFILE_METADATA_KEY, HSSK_TOKEN_SECRET_KEY, hssk_vault};
use nexa_tool_hssk::config::{HSSK_PROVIDER_ID, HsskConfig};
use nexa_tool_hssk::services::HsskSessionService;
use nexa_tool_hssk::tool::HsskTool;

fn make_jwt(exp: Option<i64>) -> String {
    let hdr = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let payload_str = match exp {
        Some(ts) => json!({"sub": "user_42", "exp": ts}).to_string(),
        None => json!({"sub": "user_42"}).to_string(),
    };
    let pay = URL_SAFE_NO_PAD.encode(payload_str);
    format!("{hdr}.{pay}.sigpart1234")
}

fn test_app_settings(dir: &tempfile::TempDir) -> AppSettings {
    AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"))
}

fn test_hssk_config(base_url: &str) -> HsskConfig {
    let mut cfg = HsskConfig {
        base_url: base_url.to_string(),
        login_url: "https://hososuckhoe.com.vn".to_string(),
        ..HsskConfig::default()
    };
    cfg.http.request_delay = 0.0;
    cfg.http.jitter = 0.0;
    cfg.http.connect_timeout = 2.0;
    cfg.http.read_timeout = 2.0;
    cfg
}

#[tokio::test]
async fn signin_v2_happy_path_and_native_headers_with_origin_referer() {
    let server = MockServer::start().await;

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
            format!("nexa/{}", nexa_platform::crate_version()).as_str(),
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

    let client = HsskAuthClient::new(test_hssk_config(&server.uri())).unwrap();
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

    let mut cfg = test_hssk_config(&server.uri());
    cfg.auth_header_profile = HeaderProfile::Browser;
    let client = HsskAuthClient::new(cfg).unwrap();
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

    let client = HsskAuthClient::new(test_hssk_config(&server.uri())).unwrap();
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

    let mut cfg = test_hssk_config(&server.uri());
    cfg.http.read_timeout = 0.25;
    let client = HsskAuthClient::new(cfg).unwrap();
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
    let app_settings = test_app_settings(&dir);
    let config = test_hssk_config(&server.uri());
    let mem = InMemorySecretStore::new();
    let vault = hssk_vault(&app_settings, mem);
    let client = HsskAuthClient::new(config).unwrap();
    let profile_path = app_settings
        .provider_secrets_dir(HSSK_PROVIDER_ID)
        .unwrap()
        .join(format!("{HSSK_PROFILE_METADATA_KEY}.json"));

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
            &vault,
            TokenData::from_token(make_jwt(Some(9_999_999_999)), None),
        )
        .await
        .unwrap();
    match &session_a.profile {
        ProfileOutcome::Loaded(p) => assert_eq!(p.identity_label(), "Bệnh viện A (CSYT 1001)"),
        other => panic!("expected loaded profile, got {other:?}"),
    }
    assert!(profile_path.exists());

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
            &vault,
            TokenData::from_token(make_jwt(Some(9_999_999_999)), None),
        )
        .await
        .unwrap();
    assert!(matches!(
        session_b.profile,
        ProfileOutcome::Unavailable { .. }
    ));
    assert!(!profile_path.exists());
}

#[test]
fn provider_vault_round_trip_fallback_and_profile_parsing() {
    let dir = tempdir().unwrap();
    let mut settings = test_app_settings(&dir);
    let mem = InMemorySecretStore::new();
    let vault = ProviderSecretVault::new(&settings, mem, HSSK_PROVIDER_ID);
    let fallback_token_file = settings
        .provider_secrets_dir(HSSK_PROVIDER_ID)
        .unwrap()
        .join(format!("{HSSK_TOKEN_SECRET_KEY}.json"));

    let td = TokenData::from_token(make_jwt(Some(4_000_000_000)), None);
    vault.save_json_secret(HSSK_TOKEN_SECRET_KEY, &td).unwrap();
    assert!(vault.store().snapshot(KR_SERVICE, "hssk:token").is_some());
    assert!(!fallback_token_file.exists());
    let loaded_tok: TokenData = vault.load_json_secret(HSSK_TOKEN_SECRET_KEY).unwrap();
    assert_eq!(loaded_tok.token, td.token);

    vault.clear_secret(HSSK_TOKEN_SECRET_KEY).unwrap();
    assert!(
        vault
            .load_json_secret::<TokenData>(HSSK_TOKEN_SECRET_KEY)
            .is_none()
    );

    // Fallback file migration into keyring
    fs::create_dir_all(fallback_token_file.parent().unwrap()).unwrap();
    fs::write(&fallback_token_file, serde_json::to_string(&td).unwrap()).unwrap();
    let migrated: TokenData = vault.load_json_secret(HSSK_TOKEN_SECRET_KEY).unwrap();
    assert_eq!(migrated.token, td.token);
    assert!(!fallback_token_file.exists());

    // File fallback when keyring write fails
    let mem_fail = InMemorySecretStore::new();
    mem_fail.set_fail_writes(true);
    let vault_fail = ProviderSecretVault::new(&settings, mem_fail, HSSK_PROVIDER_ID);
    vault_fail
        .save_json_secret(HSSK_TOKEN_SECRET_KEY, &td)
        .unwrap();
    assert!(fallback_token_file.exists());

    // Both keyring and file fail -> PersistenceFailed
    let blocker = dir.path().join("not-a-dir");
    fs::write(&blocker, b"x").unwrap();
    settings.secrets_dir_override = Some(blocker);
    let mem_fail2 = InMemorySecretStore::new();
    mem_fail2.set_fail_writes(true);
    let vault_fail2 = ProviderSecretVault::new(&settings, mem_fail2, HSSK_PROVIDER_ID);
    assert!(matches!(
        vault_fail2.save_json_secret(HSSK_TOKEN_SECRET_KEY, &td),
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
    let s2 = test_app_settings(&dir2);
    let p = parse_profile(&json!({"username": "bnh_27084_lienbao"})).unwrap();
    save_profile(&s2, &p).unwrap();
    let loaded: ProfileData = load_profile(&s2).unwrap();
    assert_eq!(loaded.identity_label(), "CSYT 27084");
}

#[tokio::test]
async fn initiate_signin_outcome_handles_200_otp_and_202_direct_token() {
    let server = MockServer::start().await;
    let client = HsskAuthClient::new(test_hssk_config(&server.uri())).unwrap();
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
    let client = HsskAuthClient::new(test_hssk_config(&server.uri())).unwrap();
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

#[test]
fn hssk_header_profile_wire_parity_auth_vs_api() {
    let mut cfg = test_hssk_config("https://api.hososuckhoe.com.vn");

    // Native profile:
    // - Auth headers INCLUDE Origin + Referer and User-Agent: nexa/<ver>
    // - API headers DO NOT include Origin + Referer, and send User-Agent: nexa/<ver>
    cfg.auth_header_profile = HeaderProfile::Native;
    let auth_native = build_auth_headers(&cfg).unwrap();
    assert_eq!(auth_native[ORIGIN], "https://hososuckhoe.com.vn");
    assert_eq!(auth_native[REFERER], "https://hososuckhoe.com.vn/");
    assert_eq!(
        auth_native[USER_AGENT].to_str().unwrap(),
        format!("nexa/{}", nexa_platform::crate_version())
    );
    assert!(!auth_native.contains_key("sec-ch-ua"));

    let api_native = build_api_headers(&cfg).unwrap();
    assert!(!api_native.contains_key(ORIGIN));
    assert!(!api_native.contains_key(REFERER));
    assert_eq!(
        api_native[USER_AGENT].to_str().unwrap(),
        format!("nexa/{}", nexa_platform::crate_version())
    );
    assert!(!api_native.contains_key("sec-ch-ua"));

    // Browser profile:
    // - Both Auth and API headers include Origin + Referer + sec-ch-ua*
    cfg.auth_header_profile = HeaderProfile::Browser;
    let auth_browser = build_auth_headers(&cfg).unwrap();
    assert_eq!(auth_browser[ORIGIN], "https://hososuckhoe.com.vn");
    assert_eq!(auth_browser[REFERER], "https://hososuckhoe.com.vn/");
    assert_eq!(auth_browser["sec-ch-ua-mobile"], "?0");
    assert!(auth_browser.contains_key("sec-ch-ua-platform"));

    let api_browser = build_api_headers(&cfg).unwrap();
    assert_eq!(api_browser[ORIGIN], "https://hososuckhoe.com.vn");
    assert_eq!(api_browser[REFERER], "https://hososuckhoe.com.vn/");
    assert_eq!(api_browser["sec-ch-ua-mobile"], "?0");
    assert!(api_browser.contains_key("sec-ch-ua-platform"));

    // Upfront Bearer header validation rejects invalid control characters
    let invalid = HsskApiClient::new("bad\ntoken", cfg, CancellationToken::new(), None);
    assert!(matches!(invalid, Err(NexaError::Http(_))));
}

#[tokio::test]
async fn hssk_api_client_profile_headers_browser_mode_and_nexa_multipart_boundary() {
    let server = MockServer::start().await;

    // 1. Native API client omits Origin/Referer, sends Bearer + User-Agent: nexa/<ver> + profile headers
    Mock::given(method("GET"))
        .and(path("/with-full-profile"))
        .and(header("authorization", "Bearer tok-secret"))
        .and(header("accept", "*/*"))
        .and(header(
            "user-agent",
            format!("nexa/{}", nexa_platform::crate_version()).as_str(),
        ))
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

    let mut client = HsskApiClient::new(
        "tok-secret",
        test_hssk_config(&server.uri()),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_profile(Some(&full_profile));
    assert_eq!(
        client.get("/with-full-profile", None).await.unwrap(),
        json!({"ok": 1})
    );

    // 2. Minimal profile falls back to "0" and omits PER_DATA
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
    let mut client_min = HsskApiClient::new(
        "tok-secret",
        test_hssk_config(&server.uri()),
        CancellationToken::new(),
        None,
    )
    .unwrap()
    .with_profile(Some(&minimal_profile));
    assert_eq!(
        client_min.get("/with-minimal-profile", None).await.unwrap(),
        json!({"ok": 2})
    );

    // 3. Clearing profile omits all 4 context headers
    Mock::given(method("GET"))
        .and(path("/without-profile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": 3})))
        .expect(1)
        .mount(&server)
        .await;

    let mut client_cleared = client.with_profile(None);
    assert_eq!(
        client_cleared.get("/without-profile", None).await.unwrap(),
        json!({"ok": 3})
    );

    // 4. Multipart uses ----NexaFormBoundary and preserves Vietnamese UTF-8
    Mock::given(method("POST"))
        .and(path("/multipart"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"saved": true})))
        .expect(1)
        .mount(&server)
        .await;

    let dto = r#"{"fullname":"Nguyễn Văn Ánh"}"#.to_string();
    assert_eq!(
        client_cleared
            .post_multipart_text("/multipart", &[("dto", dto.clone())])
            .await
            .unwrap(),
        json!({"saved": true})
    );

    // 5. Browser profile sends Origin + Referer + sec-ch-ua* on API requests
    let mut browser_cfg = test_hssk_config(&server.uri());
    browser_cfg.auth_header_profile = HeaderProfile::Browser;
    Mock::given(method("GET"))
        .and(path("/browser-api"))
        .and(header("origin", "https://hososuckhoe.com.vn"))
        .and(header("referer", "https://hososuckhoe.com.vn/"))
        .and(header("sec-ch-ua-mobile", "?0"))
        .and(header_exists("sec-ch-ua"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"browser": true})))
        .expect(1)
        .mount(&server)
        .await;
    let mut browser_client =
        HsskApiClient::new("tok-secret", browser_cfg, CancellationToken::new(), None).unwrap();
    assert_eq!(
        browser_client.get("/browser-api", None).await.unwrap(),
        json!({"browser": true})
    );

    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 5);

    // Native API request omitted Origin/Referer
    assert!(!received[0].headers.contains_key("origin"));
    assert!(!received[0].headers.contains_key("referer"));

    // Minimal profile omitted per_data
    assert!(!received[1].headers.contains_key("per_data"));

    // Cleared profile omitted all 4 context headers
    for h in ["health_facility_id", "role_type", "doctor_id", "per_data"] {
        assert!(!received[2].headers.contains_key(h));
    }

    // Multipart boundary uses NexaFormBoundary
    let mp_ct = received[3]
        .headers
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    let boundary = mp_ct
        .strip_prefix("multipart/form-data; boundary=")
        .expect("multipart/form-data boundary");
    assert!(
        boundary.starts_with("----NexaFormBoundary"),
        "expected NexaFormBoundary, got {boundary}"
    );
    let body_str = std::str::from_utf8(&received[3].body).unwrap();
    assert!(body_str.contains(&dto));
}

#[test]
fn logout_clears_profile_metadata_even_when_secret_deletion_fails() {
    let dir = tempdir().unwrap();
    let app_settings = test_app_settings(&dir);
    let mem = Arc::new(InMemorySecretStore::new());
    let dyn_store: Arc<dyn SecretStore> = Arc::clone(&mem) as Arc<dyn SecretStore>;
    let vault = hssk_vault(&app_settings, Arc::clone(&dyn_store));

    let token = TokenData::from_token(make_jwt(Some(9_999_999_999)), None);
    let profile = ProfileData {
        display_name: "Bệnh viện A".to_string(),
        username: "admin_1001_a".to_string(),
        healthfacilities_id: Some("1001".to_string()),
        ..Default::default()
    };
    vault
        .save_json_secret(HSSK_TOKEN_SECRET_KEY, &token)
        .unwrap();
    vault
        .save_metadata(HSSK_PROFILE_METADATA_KEY, &profile)
        .unwrap();

    let profile_path = app_settings
        .provider_secrets_dir(HSSK_PROVIDER_ID)
        .unwrap()
        .join(format!("{HSSK_PROFILE_METADATA_KEY}.json"));
    assert!(profile_path.exists());

    // Simulate keyring delete failure while the token remains readable in keyring.
    mem.set_fail_writes(true);
    let session_svc = HsskSessionService::with_secret_store(
        app_settings.clone(),
        HsskConfig::default(),
        Arc::clone(&dyn_store),
    );
    let logout_err = session_svc.logout().unwrap_err();
    assert!(matches!(logout_err, AuthError::PersistenceFailed { .. }));
    assert!(
        !profile_path.exists(),
        "profile.json must be deleted even when keyring secret deletion fails"
    );

    // Same guarantee for HsskTool::clear_session.
    vault
        .save_metadata(HSSK_PROFILE_METADATA_KEY, &profile)
        .unwrap();
    assert!(profile_path.exists());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let ctx = ToolContext {
        settings: app_settings.clone(),
        store,
        secrets: Arc::clone(&dyn_store),
    };
    let clear_err = HsskTool::new().clear_session(&ctx).unwrap_err();
    assert!(matches!(
        clear_err,
        NexaError::Auth(AuthError::PersistenceFailed { .. })
    ));
    assert!(
        !profile_path.exists(),
        "HsskTool::clear_session must delete profile.json even when keyring secret deletion fails"
    );
}

#[tokio::test]
async fn api_client_and_fetch_profile_reject_non_loopback_http() {
    let insecure_cfg = test_hssk_config("http://api.example.com");

    // 1. Non-loopback cleartext HTTP is rejected by HsskApiClient::new and fetch_profile.
    let api_err = HsskApiClient::new(
        "tok-secret",
        insecure_cfg.clone(),
        CancellationToken::new(),
        None,
    )
    .unwrap_err();
    assert!(matches!(
        api_err,
        NexaError::Auth(AuthError::InsecureEndpoint { ref url }) if url == "http://api.example.com"
    ));

    let profile_headers = build_auth_headers(&insecure_cfg).unwrap();
    let profile_err = fetch_profile(&insecure_cfg, "tok-secret", profile_headers, None)
        .await
        .unwrap_err();
    assert_eq!(
        profile_err,
        AuthError::InsecureEndpoint {
            url: "http://api.example.com".to_string(),
        }
    );

    // 2. Loopback http://127.0.0.1:<port> is allowed for both HsskApiClient and fetch_profile.
    let server = MockServer::start().await;
    assert!(server.uri().starts_with("http://127.0.0.1:"));

    Mock::given(method("GET"))
        .and(path("/ping"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Trạm Y tế Loopback",
                "username": "tyt_27084_test"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let loopback_cfg = test_hssk_config(&server.uri());
    let mut api_client = HsskApiClient::new(
        "tok-secret",
        loopback_cfg.clone(),
        CancellationToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(
        api_client.get("/ping", None).await.unwrap(),
        json!({"ok": true})
    );

    let loopback_headers = build_auth_headers(&loopback_cfg).unwrap();
    let loaded_profile = fetch_profile(&loopback_cfg, "tok-secret", loopback_headers, None)
        .await
        .unwrap()
        .expect("loopback profile should load");
    assert_eq!(
        loaded_profile.identity_label(),
        "Trạm Y tế Loopback (CSYT 27084)"
    );

    // 3. HTTPS endpoints are accepted by HsskApiClient::new and pass fetch_profile URL validation.
    let https_cfg = test_hssk_config("https://api.hososuckhoe.com.vn");
    assert!(HsskApiClient::new("tok-secret", https_cfg, CancellationToken::new(), None).is_ok());

    let unused_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let https_local_cfg = test_hssk_config(&format!("https://127.0.0.1:{unused_port}"));
    let https_headers = build_auth_headers(&https_local_cfg).unwrap();
    let https_profile_err = fetch_profile(&https_local_cfg, "tok-secret", https_headers, None)
        .await
        .unwrap_err();
    assert!(
        !matches!(https_profile_err, AuthError::InsecureEndpoint { .. }),
        "https:// endpoint must pass URL validation, got {https_profile_err:?}"
    );
}

#[tokio::test]
async fn inflight_refresh_profile_does_not_resurrect_profile_after_logout() {
    use tokio::sync::Notify;
    use wiremock::{Request, Respond};

    struct DelayedProfileResponder {
        started: Arc<Notify>,
    }

    impl Respond for DelayedProfileResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.started.notify_one();
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(200))
                .set_body_json(json!({
                    "data": {
                        "fullname": "Bệnh viện A",
                        "username": "admin_1001_a",
                        "healthfacilitiesId": "1001"
                    }
                }))
        }
    }

    let server = MockServer::start().await;
    let started = Arc::new(Notify::new());
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(DelayedProfileResponder {
            started: Arc::clone(&started),
        })
        .expect(1)
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let app_settings = test_app_settings(&dir);
    let cfg = test_hssk_config(&server.uri());
    let mem = Arc::new(InMemorySecretStore::new());
    let dyn_store: Arc<dyn SecretStore> = Arc::clone(&mem) as Arc<dyn SecretStore>;
    let vault = hssk_vault(&app_settings, Arc::clone(&dyn_store));

    let token_a = TokenData::from_token(make_jwt(Some(9_999_999_999)), None);
    vault
        .save_json_secret(HSSK_TOKEN_SECRET_KEY, &token_a)
        .unwrap();

    let session_svc =
        HsskSessionService::with_secret_store(app_settings.clone(), cfg, Arc::clone(&dyn_store));

    let (refresh_res, logout_res) =
        tokio::join!(session_svc.refresh_profile(&token_a.token), async {
            started.notified().await;
            session_svc.logout()
        });

    logout_res.unwrap();
    let outcome = refresh_res.unwrap();
    assert!(
        matches!(outcome, ProfileOutcome::Unavailable { .. }),
        "expected ProfileOutcome::Unavailable after logout, got {outcome:?}"
    );
    assert_eq!(session_svc.load_cached_profile(), None);
}

#[tokio::test]
async fn inflight_refresh_profile_does_not_overwrite_switched_account_profile() {
    use tokio::sync::Notify;
    use wiremock::{Request, Respond};

    struct DelayedAccountAResponder {
        started: Arc<Notify>,
    }

    impl Respond for DelayedAccountAResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.started.notify_one();
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(250))
                .set_body_json(json!({
                    "data": {
                        "fullname": "Bệnh viện A",
                        "username": "admin_1001_a",
                        "healthfacilitiesId": "1001"
                    }
                }))
        }
    }

    let server = MockServer::start().await;
    let started = Arc::new(Notify::new());

    let hdr_a = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let pay_a =
        URL_SAFE_NO_PAD.encode(json!({"sub": "user_a", "exp": 9_999_999_999_i64}).to_string());
    let jwt_a = format!("{hdr_a}.{pay_a}.sig_a");

    let pay_b =
        URL_SAFE_NO_PAD.encode(json!({"sub": "user_b", "exp": 9_999_999_999_i64}).to_string());
    let jwt_b = format!("{hdr_a}.{pay_b}.sig_b");

    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .and(header("authorization", format!("Bearer {jwt_a}")))
        .respond_with(DelayedAccountAResponder {
            started: Arc::clone(&started),
        })
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .and(header("authorization", format!("Bearer {jwt_b}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Bệnh viện B",
                "username": "admin_2002_b",
                "healthfacilitiesId": "2002"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let app_settings = test_app_settings(&dir);
    let cfg = test_hssk_config(&server.uri());
    let mem = Arc::new(InMemorySecretStore::new());
    let dyn_store: Arc<dyn SecretStore> = Arc::clone(&mem) as Arc<dyn SecretStore>;
    let vault = hssk_vault(&app_settings, Arc::clone(&dyn_store));

    let token_a = TokenData::from_token(jwt_a, None);
    let token_b = TokenData::from_token(jwt_b, None);
    vault
        .save_json_secret(HSSK_TOKEN_SECRET_KEY, &token_a)
        .unwrap();

    let session_svc =
        HsskSessionService::with_secret_store(app_settings.clone(), cfg, Arc::clone(&dyn_store));

    let (refresh_a_res, commit_b_res) =
        tokio::join!(session_svc.refresh_profile(&token_a.token), async {
            started.notified().await;
            session_svc
                .commit_authenticated_session(token_b.clone())
                .await
        });

    let session_b = commit_b_res.unwrap();
    match session_b.profile {
        ProfileOutcome::Loaded(ref p) => {
            assert_eq!(p.healthfacilities_id.as_deref(), Some("2002"));
        }
        other => panic!("expected Account B profile loaded, got {other:?}"),
    }

    let outcome_a = refresh_a_res.unwrap();
    assert!(
        matches!(outcome_a, ProfileOutcome::Unavailable { .. }),
        "expected Account A refresh_profile to return Unavailable after switch, got {outcome_a:?}"
    );

    let cached = session_svc
        .load_cached_profile()
        .expect("Account B profile.json must remain intact");
    assert_eq!(cached.healthfacilities_id.as_deref(), Some("2002"));
    assert_eq!(cached.username, "admin_2002_b");
}
