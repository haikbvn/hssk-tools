use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use tempfile::tempdir;

use hssk_core::auth::login::{Credentials, OtpCode};
use hssk_core::auth::profile::extract_facility_id;
use hssk_core::auth::token_store::{
    InMemorySecretStore, KR_SERVICE, KR_USER, TokenData, TokenStore, decode_exp, mask,
};
use hssk_core::config::Settings;
use hssk_core::errors::AuthError;
use hssk_core::events::{MessageCode, Msg, render_en};
use hssk_core::events::{RowStatus, render_status_en};
use hssk_core::lock::SingleInstanceLock;
use hssk_core::logging::redact_secrets;
use hssk_core::ui_settings::{RECENT_FILES_LIMIT, UiSettings};

fn make_jwt(exp: i64) -> String {
    let h = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let p = URL_SAFE_NO_PAD.encode(json!({"sub": "u", "exp": exp}).to_string());
    format!("{h}.{p}.sigpart123456")
}

#[test]
fn token_store_round_trip_and_legacy_file_migration_without_real_keyring() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mem = InMemorySecretStore::new();
    let store = TokenStore::with_store(&settings, mem);

    // 1. Save & load via in-memory secret store
    let td = TokenData::from_token(make_jwt(4_000_000_000), None);
    store.save_token(&td).unwrap();
    assert!(store.store().snapshot(KR_SERVICE, KR_USER).is_some());
    assert!(!settings.token_file().unwrap().exists());
    assert_eq!(store.load_token().unwrap().token, td.token);

    // 2. Clear removes secret from store
    store.clear_token().unwrap();
    assert!(store.load_token().is_none());

    // 3. Legacy file present -> load migrates to store and deletes token.json
    let legacy_path = settings.token_file().unwrap();
    fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    fs::write(&legacy_path, serde_json::to_string(&td).unwrap()).unwrap();

    let migrated = store.load_token().unwrap();
    assert_eq!(migrated.token, td.token);
    assert!(!legacy_path.exists());
    assert!(store.store().snapshot(KR_SERVICE, KR_USER).is_some());
}

#[test]
fn token_store_file_fallback_and_persistence_failed_when_both_fail() {
    let dir = tempdir().unwrap();
    let mut settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mem = InMemorySecretStore::new();
    mem.set_fail_writes(true);
    let store = TokenStore::with_store(&settings, mem);

    let td = TokenData::from_token(make_jwt(4_000_000_000), None);
    store.save_token(&td).unwrap();
    assert!(settings.token_file().unwrap().exists());

    // Force fallback file failure by pointing secrets_dir at a regular file
    let blocker = dir.path().join("not-a-dir");
    fs::write(&blocker, b"x").unwrap();
    settings.secrets_dir_override = Some(blocker);

    let mem2 = InMemorySecretStore::new();
    mem2.set_fail_writes(true);
    let store2 = TokenStore::with_store(&settings, mem2);
    let err = store2.save_token(&td).unwrap_err();
    assert!(matches!(err, AuthError::PersistenceFailed { .. }));
}

#[test]
fn mask_decode_exp_and_is_valid_skew() {
    assert_eq!(mask("short"), "***");
    assert_eq!(mask("123456789012"), "***");
    assert_eq!(mask("abcdef123456wxyz"), "abcdef…wxyz");

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let valid_jwt = make_jwt(now + 600);
    assert_eq!(decode_exp(&valid_jwt), Some(now + 600));
    assert_eq!(decode_exp("bad.jwt"), None);

    let td_valid = TokenData::from_token(valid_jwt, None);
    assert!(td_valid.is_valid(120));
    assert!(!td_valid.is_valid(700));
}

#[test]
fn redact_secrets_and_debug_impls_hide_credentials() {
    let jwt = make_jwt(1_800_000_000);
    let raw = format!(
        "Authorization: Bearer abcDEF12345 token={jwt} {{\"username\":\"u\",\"password\":\"mySecret!\",\"otp\":\"012345\",\"access_token\":\"tok\",\"refresh_token\":\"ref\",\"phoneNumber\":null,\"captcha\":null}}"
    );
    let cleaned = redact_secrets(&raw);
    assert!(!cleaned.contains("abcDEF12345"));
    assert!(!cleaned.contains(&jwt));
    assert!(!cleaned.contains("mySecret!"));
    assert!(!cleaned.contains("012345"));
    assert!(!cleaned.contains("\"tok\""));
    assert!(!cleaned.contains("\"ref\""));

    let creds = Credentials::new("user_1", "super_secret_pw");
    let otp = OtpCode::new("012345");
    let creds_dbg = format!("{creds:?}");
    let otp_dbg = format!("{otp:?}");
    assert!(!creds_dbg.contains("super_secret_pw"));
    assert!(creds_dbg.contains("<redacted>"));
    assert!(!otp_dbg.contains("012345"));
    assert!(otp_dbg.contains("<redacted>"));
}

#[test]
fn ui_settings_round_trip_and_recent_cap() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    let mut ui = UiSettings::load(&settings).unwrap();
    ui.last_username = Some("admin_99_1".to_string());
    ui.terms_accepted = true;
    for i in 0..8 {
        ui.push_recent_file(format!("/tmp/file_{i}.xlsx"));
    }
    assert_eq!(ui.recent_files.len(), RECENT_FILES_LIMIT);
    assert_eq!(ui.recent_files[0], "/tmp/file_7.xlsx");

    ui.save(&settings).unwrap();
    let reloaded = UiSettings::load(&settings).unwrap();
    assert_eq!(reloaded.last_username.as_deref(), Some("admin_99_1"));
    assert!(reloaded.terms_accepted);
    assert_eq!(reloaded.recent_files.len(), RECENT_FILES_LIMIT);

    let json_text = fs::read_to_string(settings.ui_settings_file().unwrap()).unwrap();
    assert!(!json_text.contains("password"));
    assert!(!json_text.contains("access_token"));
}

#[test]
fn facility_id_extraction_and_lock_file_work() {
    assert_eq!(
        extract_facility_id("admin_20045_hssk").as_deref(),
        Some("20045")
    );
    assert_eq!(extract_facility_id("plainuser"), None);

    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("hssk-gui.lock");
    let lock1 = SingleInstanceLock::try_acquire(&lock_path).unwrap();
    assert!(lock1.is_some());
    let lock2 = SingleInstanceLock::try_acquire(&lock_path).unwrap();
    assert!(lock2.is_none());
    drop(lock1);
    let lock3 = SingleInstanceLock::try_acquire(&lock_path).unwrap();
    assert!(lock3.is_some());
}

#[test]
fn events_render_en_matches_golden_codes() {
    let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/vi_messages_golden.json");
    let raw = fs::read_to_string(&golden_path).expect("golden fixture must exist");
    let doc: Value = serde_json::from_str(&raw).expect("valid golden json");

    let statuses = doc["statuses"]
        .as_object()
        .expect("golden fixture must contain statuses map");
    assert!(!statuses.is_empty());

    for (key, entry) in statuses {
        let status: RowStatus = serde_json::from_value(Value::String(key.clone()))
            .unwrap_or_else(|e| panic!("missing RowStatus variant for {key}: {e}"));
        let expected_en = entry["en"].as_str().expect("status en string");
        assert_eq!(render_status_en(status), expected_en, "mismatch for {key}");
    }

    let messages = doc["messages"]
        .as_object()
        .expect("golden fixture must contain messages map");
    assert!(!messages.is_empty());

    let msg = Msg::new(MessageCode::AuthOtpSent).with("phone", "0976xxxxxx");
    assert!(render_en(&msg).contains("0976xxxxxx"));
}
