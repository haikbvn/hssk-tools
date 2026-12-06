use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zeroize::Zeroize;
use zip::ZipArchive;

use nexa_platform::CancellationToken;
use nexa_platform::api::adapters::DriftTracker;
use nexa_platform::config::{
    APP_BUNDLE_ID, APP_DISPLAY_NAME, APP_NAME, AppSettings, validate_segment, write_atomic,
};
use nexa_platform::errors::{AuthError, NexaError};
use nexa_platform::events::{
    LogEvent, LogLevel, MessageCode, Msg, RowStatus, Status, param_is_truthy, param_joined_repr,
    param_text, render_en, render_log_en, render_status_en,
};
use nexa_platform::http::{HttpThrottleConfig, build_http_client};
use nexa_platform::lock::{RunLock, SingleInstanceLock};
use nexa_platform::logging::redact_secrets;
use nexa_platform::maintenance::{find_old_runs, purge_runs};
use nexa_platform::secrets::{
    Credentials, InMemorySecretStore, KR_SERVICE, OtpCode, ProviderSecretVault, SecretStore,
    TokenData, decode_exp, mask,
};
use nexa_platform::support_bundle::build_support_bundle;
use nexa_platform::ui_settings::{
    BatchUiDefaults, Language, ThemePreference, UiSettings, clamp_ui_zoom,
};
use nexa_platform::updater::{
    Asset, GITHUB_REPO, LATEST_RELEASE_URL, RELEASES_PAGE_URL, UpdateDownloadError, download_asset,
    extract_release_info, fetch_release_info, is_newer, parse_version, select_asset,
};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

fn make_jwt(exp: i64) -> String {
    let h = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let p = URL_SAFE_NO_PAD.encode(json!({"sub": "u", "exp": exp}).to_string());
    format!("{h}.{p}.sigpart123456")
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct MockProfileMeta {
    username: String,
    org: String,
}

#[test]
fn provider_secret_vault_isolates_providers_supports_arc_and_0o600_fallback() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    let mem = Arc::new(InMemorySecretStore::new());
    let dyn_store: Arc<dyn SecretStore> = Arc::clone(&mem) as Arc<dyn SecretStore>;

    let hssk_vault = ProviderSecretVault::new(&settings, Arc::clone(&dyn_store), "hssk");
    let mock_vault = ProviderSecretVault::new(&settings, Arc::clone(&dyn_store), "mock-portal");

    let tok_hssk = TokenData::from_token(make_jwt(1_900_000_000), None);
    let tok_mock = TokenData::from_token("mock-opaque-token-123456", Some(1_950_000_000));

    hssk_vault.save_json_secret("token", &tok_hssk).unwrap();
    mock_vault.save_json_secret("token", &tok_mock).unwrap();

    // Keyring entries are scoped under ("nexa", "{provider_id}:{key}")
    assert!(mem.snapshot(KR_SERVICE, "hssk:token").is_some());
    assert!(mem.snapshot(KR_SERVICE, "mock-portal:token").is_some());
    assert_eq!(
        hssk_vault
            .load_json_secret::<TokenData>("token")
            .unwrap()
            .token,
        tok_hssk.token
    );
    assert_eq!(
        mock_vault
            .load_json_secret::<TokenData>("token")
            .unwrap()
            .token,
        tok_mock.token
    );

    // Clearing one provider leaves the other untouched
    mock_vault.clear_secret("token").unwrap();
    assert!(mock_vault.load_json_secret::<TokenData>("token").is_none());
    assert!(hssk_vault.load_json_secret::<TokenData>("token").is_some());

    // Simulated keyring write failure triggers 0o600 file fallback inside 0o700 provider dir
    mem.set_fail_writes(true);
    mock_vault.save_json_secret("token", &tok_mock).unwrap();
    let fallback_path = settings
        .provider_secrets_dir("mock-portal")
        .unwrap()
        .join("token.json");
    assert!(fallback_path.is_file());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file_mode = fs::metadata(&fallback_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        let dir_mode = fs::metadata(fallback_path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
    }

    // Read failure on keyring falls back to disk, and once writes recover it migrates back
    mem.set_fail_reads(true);
    mem.set_fail_writes(false);
    let migrated = mock_vault.load_json_secret::<TokenData>("token").unwrap();
    assert_eq!(migrated.token, tok_mock.token);
    assert!(!fallback_path.exists());
    assert!(mem.snapshot(KR_SERVICE, "mock-portal:token").is_some());
    mem.set_fail_reads(false);

    // Non-secret metadata is also provider-scoped on disk
    let meta_hssk = MockProfileMeta {
        username: "u_hssk".into(),
        org: "Clinic A".into(),
    };
    let meta_mock = MockProfileMeta {
        username: "u_mock".into(),
        org: "Portal B".into(),
    };
    hssk_vault.save_metadata("profile", &meta_hssk).unwrap();
    mock_vault.save_metadata("profile", &meta_mock).unwrap();
    assert_eq!(
        hssk_vault.load_metadata::<MockProfileMeta>("profile"),
        Some(meta_hssk)
    );
    assert_eq!(
        mock_vault.load_metadata::<MockProfileMeta>("profile"),
        Some(meta_mock)
    );
    hssk_vault.clear_metadata("profile").unwrap();
    assert!(
        hssk_vault
            .load_metadata::<MockProfileMeta>("profile")
            .is_none()
    );
    assert!(
        mock_vault
            .load_metadata::<MockProfileMeta>("profile")
            .is_some()
    );

    // Path traversal rejected in provider_id and key
    let bad_vault = ProviderSecretVault::new(&settings, Arc::clone(&dyn_store), "../evil");
    assert!(bad_vault.save_json_secret("token", &tok_mock).is_err());
    assert!(hssk_vault.save_json_secret("../bad", &tok_mock).is_err());

    // Helper functions & Zeroize sanity
    assert_eq!(mask("short"), "***");
    assert_eq!(mask("1234567890abcdef"), "123456…cdef");
    assert_eq!(decode_exp(&make_jwt(1_900_000_000)), Some(1_900_000_000));
    let mut creds = Credentials::new("alice", "super-secret-pass");
    assert!(!format!("{creds:?}").contains("super-secret-pass"));
    creds.zeroize();
    let mut otp = OtpCode::new("004219");
    assert_eq!(otp.as_str(), "004219");
    assert!(!format!("{otp:?}").contains("004219"));
    otp.zeroize();
}

#[test]
fn vault_preserves_newer_fallback_secret_over_stale_keyring() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mem = Arc::new(InMemorySecretStore::new());
    let vault = ProviderSecretVault::new(&settings, Arc::clone(&mem), "hssk");

    // 1. Account A saved normally into keyring.
    let tok_a = TokenData::from_token("account-a-token-123456", Some(1_900_000_000));
    vault.save_json_secret("token", &tok_a).unwrap();
    let fallback_path = settings
        .provider_secrets_dir("hssk")
        .unwrap()
        .join("token.json");
    assert!(!fallback_path.exists());
    assert!(mem.snapshot(KR_SERVICE, "hssk:token").is_some());

    // 2. Account B save hits a transient keyring write failure -> writes newer fallback file
    //    while Account A stays in the keyring (since delete_secret also fails while writes fail).
    mem.set_fail_writes(true);
    let tok_b = TokenData::from_token("account-b-token-789012", Some(1_950_000_000));
    vault.save_json_secret("token", &tok_b).unwrap();
    assert!(fallback_path.is_file());

    // 3. Keyring recovers: load_json_secret MUST return Account B (never stale Account A) and
    //    migrate Account B into the keyring before deleting the fallback file.
    mem.set_fail_writes(false);
    let loaded = vault.load_json_secret::<TokenData>("token").unwrap();
    assert_eq!(loaded.token, tok_b.token);
    assert!(!fallback_path.exists());

    // Subsequent loads continue returning Account B from the keyring.
    let loaded_again = vault.load_json_secret::<TokenData>("token").unwrap();
    assert_eq!(loaded_again.token, tok_b.token);
}

#[test]
fn vault_reads_legacy_bare_json_and_handles_clear_secret_on_fallback_host() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mem = Arc::new(InMemorySecretStore::new());
    let vault = ProviderSecretVault::new(&settings, Arc::clone(&mem), "hssk");

    // Legacy bare JSON in keyring (un-enveloped) still deserializes cleanly.
    let tok_legacy_kr = TokenData::from_token("legacy-kr-token-123456", Some(1_900_000_000));
    mem.set_secret(
        KR_SERVICE,
        "hssk:token",
        &serde_json::to_string(&tok_legacy_kr).unwrap(),
    )
    .unwrap();
    let loaded_legacy = vault.load_json_secret::<TokenData>("token").unwrap();
    assert_eq!(loaded_legacy.token, tok_legacy_kr.token);

    // Legacy bare JSON in fallback file beats legacy bare JSON in keyring (mtime / tie-break).
    let tok_legacy_file = TokenData::from_token("legacy-file-token-987654", Some(1_950_000_000));
    let fallback_path = settings
        .ensure_provider_secrets_dir("hssk")
        .unwrap()
        .join("token.json");
    fs::write(
        &fallback_path,
        serde_json::to_string(&tok_legacy_file).unwrap(),
    )
    .unwrap();
    let migrated = vault.load_json_secret::<TokenData>("token").unwrap();
    assert_eq!(migrated.token, tok_legacy_file.token);
    assert!(!fallback_path.exists());

    // When keyring delete fails AND the secret remains readable via get_secret (Ok(Some(_))),
    // clear_secret MUST return Err(AuthError::PersistenceFailed).
    mem.set_fail_writes(true);
    mem.set_fail_reads(false);
    let err = vault.clear_secret("token").unwrap_err();
    assert!(matches!(err, AuthError::PersistenceFailed { .. }));
    assert_eq!(
        vault.load_json_secret::<TokenData>("token").unwrap().token,
        tok_legacy_file.token
    );

    // On a fallback-only host where the keyring is completely unavailable (reads + writes fail),
    // saving writes the fallback file and clear_secret succeeds once the fallback file is deleted.
    let fallback_mem = Arc::new(InMemorySecretStore::new());
    fallback_mem.set_fail_reads(true);
    fallback_mem.set_fail_writes(true);
    let fallback_vault = ProviderSecretVault::new(&settings, fallback_mem, "fallback-only");
    let tok_fb = TokenData::from_token("fallback-host-token-111111", Some(1_990_000_000));
    fallback_vault.save_json_secret("token", &tok_fb).unwrap();
    let fb_path = settings
        .provider_secrets_dir("fallback-only")
        .unwrap()
        .join("token.json");
    assert!(fb_path.is_file());

    fallback_vault.clear_secret("token").unwrap();
    assert!(!fb_path.exists());
    assert!(
        fallback_vault
            .load_json_secret::<TokenData>("token")
            .is_none()
    );
}

#[test]
fn app_settings_env_vars_and_path_traversal_validation() {
    assert_eq!(APP_NAME, "nexa");
    assert_eq!(APP_DISPLAY_NAME, "Nexa");
    assert_eq!(APP_BUNDLE_ID, "com.haikbvn.nexa");

    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    assert_eq!(settings.db_file().unwrap(), dir.path().join("data/nexa.db"));
    assert_eq!(
        settings.log_file().unwrap(),
        dir.path().join("data/logs/nexa.log")
    );
    assert_eq!(
        settings.gui_lock_file().unwrap(),
        dir.path().join("data/nexa-gui.lock")
    );
    assert_eq!(
        settings.run_lock_file().unwrap(),
        dir.path().join("data/nexa.lock")
    );
    assert_eq!(
        settings.tool_run_lock_file("hssk").unwrap(),
        dir.path().join("data/locks/hssk.lock")
    );
    assert_eq!(
        settings.tool_output_dir("hssk").unwrap(),
        dir.path().join("data/output/hssk")
    );
    assert_eq!(
        settings.tool_config_dir("hssk").unwrap(),
        dir.path().join("cfg/tools/hssk")
    );
    assert_eq!(
        settings
            .tool_workflow_config_dir("hssk", "health-checkup")
            .unwrap(),
        dir.path().join("cfg/tools/hssk/health-checkup")
    );
    assert_eq!(
        settings.provider_secrets_dir("hssk").unwrap(),
        dir.path().join("data/secrets/hssk")
    );

    // Path traversal & invalid segments must fail cleanly
    for bad in [
        "",
        "   ",
        ".",
        "..",
        "../escape",
        "a/b",
        "a\\b",
        "a\0b",
        ":",
        "a:b",
        "C:secret",
    ] {
        assert!(
            validate_segment("test", bad).is_err(),
            "expected err for {bad:?}"
        );
        assert!(settings.tool_config_dir(bad).is_err());
        assert!(settings.tool_output_dir(bad).is_err());
        assert!(settings.tool_run_lock_file(bad).is_err());
        assert!(settings.provider_secrets_dir(bad).is_err());
        assert!(settings.tool_workflow_config_dir("hssk", bad).is_err());
    }

    // Env var parsing for AppSettings::from_env and HttpThrottleConfig::from_env_with_prefix
    let _guard = ENV_MUTEX.lock().unwrap();
    let env_pairs = [
        ("NEXA_DATA_DIR", "/tmp/nexa-test-data"),
        ("NEXA_CONFIG_DIR", "/tmp/nexa-test-cfg"),
        ("NEXA_SECRETS_DIR", "/tmp/nexa-test-sec"),
        ("NEXA_OUTPUT_RETENTION_DAYS", "30"),
        ("NEXA_HTTP_REQUEST_DELAY", "2.5"),
        ("NEXA_HTTP_JITTER", "0.75"),
        ("NEXA_HTTP_MAX_RETRIES", "6"),
        ("NEXA_HTTP_BACKOFF_BASE", "1.5"),
        ("NEXA_HTTP_BACKOFF_CAP", "45.0"),
        ("NEXA_HTTP_CIRCUIT_BREAKER_THRESHOLD", "8"),
        ("NEXA_HTTP_CONNECT_TIMEOUT", "12.0"),
        ("NEXA_HTTP_READ_TIMEOUT", "60.0"),
        ("NEXA_MOCK_REQUEST_DELAY", "0.25"),
    ];
    unsafe {
        for (k, v) in &env_pairs {
            std::env::set_var(k, v);
        }
    }

    let loaded = AppSettings::from_env();
    let tool_http = HttpThrottleConfig::from_env_with_prefix("NEXA_MOCK", &loaded.default_http);

    unsafe {
        for (k, _) in &env_pairs {
            std::env::remove_var(k);
        }
    }

    assert_eq!(
        loaded.data_dir().unwrap(),
        PathBuf::from("/tmp/nexa-test-data")
    );
    assert_eq!(
        loaded.config_dir().unwrap(),
        PathBuf::from("/tmp/nexa-test-cfg")
    );
    assert_eq!(
        loaded.secrets_dir().unwrap(),
        PathBuf::from("/tmp/nexa-test-sec")
    );
    assert_eq!(loaded.output_retention_days, 30);
    assert_eq!(loaded.default_http.request_delay, 2.5);
    assert_eq!(loaded.default_http.jitter, 0.75);
    assert_eq!(loaded.default_http.max_retries, 6);
    assert_eq!(loaded.default_http.backoff_base, 1.5);
    assert_eq!(loaded.default_http.backoff_cap, 45.0);
    assert_eq!(loaded.default_http.circuit_breaker_threshold, 8);
    assert_eq!(loaded.default_http.connect_timeout, 12.0);
    assert_eq!(loaded.default_http.read_timeout, 60.0);

    // Prefix override takes `NEXA_MOCK_REQUEST_DELAY` and falls back to `loaded.default_http`
    assert_eq!(tool_http.request_delay, 0.25);
    assert_eq!(tool_http.max_retries, 6);
    assert_eq!(tool_http.read_timeout, 60.0);
}

#[test]
fn ui_settings_json_round_trip_tool_settings_and_corrupt_backup() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    let mut ui = UiSettings::load(&settings).unwrap();
    assert_eq!(ui.language, Language::Vi);
    assert!(!ui.terms_accepted);
    assert_eq!(ui.last_tool_id, None);
    assert_eq!(ui.last_workflow_id, None);
    assert_eq!(ui.batch_defaults, BatchUiDefaults::default());
    assert_eq!(ui.theme, ThemePreference::System);
    assert!(!ui.sidebar_collapsed);
    assert_eq!(ui.ui_zoom, 1.0);
    assert!(ui.tool_settings.is_empty());

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct ToolAConfig {
        last_file: Option<String>,
        trim_whitespace: bool,
    }

    ui.language = Language::En;
    ui.terms_accepted = true;
    ui.last_tool_id = Some("hssk".into());
    ui.last_workflow_id = Some("health-checkup".into());
    ui.batch_defaults = BatchUiDefaults {
        delay: 1.5,
        limit: 50,
        dry_run: false,
    };
    ui.theme = ThemePreference::Dark;
    ui.sidebar_collapsed = true;
    ui.ui_zoom = clamp_ui_zoom(1.25);
    ui.set_tool_settings(
        "excel-clean",
        &ToolAConfig {
            last_file: Some("/tmp/in.xlsx".into()),
            trim_whitespace: true,
        },
    )
    .unwrap();
    ui.set_tool_settings("hssk", &json!({"mode": "create"}))
        .unwrap();

    ui.save(&settings).unwrap();
    let reloaded = UiSettings::load(&settings).unwrap();
    assert_eq!(reloaded.language, Language::En);
    assert!(reloaded.terms_accepted);
    assert_eq!(reloaded.last_tool_id.as_deref(), Some("hssk"));
    assert_eq!(reloaded.last_workflow_id.as_deref(), Some("health-checkup"));
    assert_eq!(reloaded.batch_defaults.delay, 1.5);
    assert_eq!(reloaded.batch_defaults.limit, 50);
    assert!(!reloaded.batch_defaults.dry_run);
    assert_eq!(reloaded.theme, ThemePreference::Dark);
    assert!(reloaded.sidebar_collapsed);
    assert_eq!(reloaded.ui_zoom, 1.25);
    assert_eq!(
        reloaded.get_tool_settings::<ToolAConfig>("excel-clean"),
        ToolAConfig {
            last_file: Some("/tmp/in.xlsx".into()),
            trim_whitespace: true,
        }
    );
    assert_eq!(
        reloaded.get_tool_settings::<ToolAConfig>("missing-tool"),
        ToolAConfig::default()
    );

    let json_text = fs::read_to_string(settings.ui_settings_file().unwrap()).unwrap();
    assert!(!json_text.contains("password"));
    assert!(!json_text.contains("access_token"));
    assert!(json_text.contains("\"theme\": \"dark\""));

    // Corrupt ui-settings.json is moved to ui-settings.corrupt.json and defaults are returned
    let ui_path = settings.ui_settings_file().unwrap();
    fs::write(&ui_path, "{corrupt json").unwrap();
    let recovered = UiSettings::load(&settings).unwrap();
    assert!(!recovered.terms_accepted);
    assert_eq!(recovered.theme, ThemePreference::System);
    assert!(!ui_path.exists());
    let backup = ui_path.with_extension("corrupt.json");
    assert_eq!(fs::read_to_string(backup).unwrap(), "{corrupt json");
}

#[test]
fn locks_maintenance_nested_runs_and_redact_secrets() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    // SingleInstanceLock
    let gui_lock_path = settings.gui_lock_file().unwrap();
    let lock1 = SingleInstanceLock::try_acquire(&gui_lock_path).unwrap();
    assert!(lock1.is_some());
    assert!(
        SingleInstanceLock::try_acquire(&gui_lock_path)
            .unwrap()
            .is_none()
    );
    drop(lock1);
    assert!(
        SingleInstanceLock::try_acquire(&gui_lock_path)
            .unwrap()
            .is_some()
    );

    // RunLock::acquire_for_tool contention & per-tool isolation
    let hssk_lock = RunLock::acquire_for_tool(&settings, "hssk").unwrap();
    assert!(matches!(
        RunLock::acquire_for_tool(&settings, "hssk").unwrap_err(),
        NexaError::AlreadyRunning
    ));
    // Unrelated tool lock does not contend
    let other_lock = RunLock::acquire_for_tool(&settings, "excel-clean").unwrap();
    drop(other_lock);
    drop(hssk_lock);
    let _reacquired = RunLock::acquire_for_tool(&settings, "hssk").unwrap();

    // Global RunLock::acquire_for_settings contention
    let global_lock = RunLock::acquire_for_settings(&settings).unwrap();
    assert!(matches!(
        RunLock::acquire_for_settings(&settings).unwrap_err(),
        NexaError::AlreadyRunning
    ));
    drop(global_lock);

    // Maintenance: scans both <output_dir>/run-* and <output_dir>/<tool_id>/run-*
    let base = settings.output_dir().unwrap();
    let flat_old = base.join("run-20200101");
    let nested_old = settings
        .tool_output_dir("hssk")
        .unwrap()
        .join("run-20200102");
    let unrelated = base.join("keep-me");
    fs::create_dir_all(&flat_old).unwrap();
    fs::create_dir_all(&nested_old).unwrap();
    fs::create_dir_all(&unrelated).unwrap();
    let future_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        + 10.0 * 86_400.0;
    let found = find_old_runs(&base, 5, Some(future_now));
    assert_eq!(found, vec![nested_old.clone(), flat_old.clone()]);
    assert_eq!(find_old_runs(&base, 0, Some(future_now)).len(), 0);
    assert_eq!(purge_runs(&found), 2);
    assert!(!flat_old.exists());
    assert!(!nested_old.exists());
    assert!(unrelated.exists());

    // Secret redaction
    let jwt = make_jwt(1_800_000_000);
    let raw = format!(
        "Authorization: Bearer abcDEF12345 token={jwt} phone=0976123456 {{\"password\":\"mySecret!\",\"otp\":\"012345\",\"access_token\":\"tok\",\"refresh_token\":\"ref\"}}"
    );
    let cleaned = redact_secrets(&raw);
    assert!(!cleaned.contains("abcDEF12345"));
    assert!(!cleaned.contains(&jwt));
    assert!(!cleaned.contains("mySecret!"));
    assert!(!cleaned.contains("012345"));
    assert!(!cleaned.contains("0976123456"));
}

#[test]
fn support_bundle_redacts_logs_and_excludes_secrets_and_sqlite_db() {
    let dir = tempdir().unwrap();
    let s = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    let jwt = make_jwt(1_900_000_000);
    fs::create_dir_all(s.logs_dir().unwrap()).unwrap();
    fs::write(
        s.log_file().unwrap(),
        format!("DEBUG Bearer {jwt} password=topsecret phoneNumber=0976123456\n"),
    )
    .unwrap();
    fs::write(
        s.logs_dir().unwrap().join("nexa.log.1"),
        format!("old {jwt}\n"),
    )
    .unwrap();

    // Secrets directory (must NEVER enter support bundle)
    let psec = s.ensure_provider_secrets_dir("hssk").unwrap();
    fs::write(psec.join("token.json"), "super-secret-token").unwrap();
    fs::write(psec.join("profile.json"), "{\"username\":\"u\"}").unwrap();

    // SQLite WAL files (must NEVER enter support bundle)
    fs::write(s.db_file().unwrap(), "SQLITE-PII-CCCD-027148003240").unwrap();
    fs::write(
        s.data_dir().unwrap().join("nexa.db-wal"),
        "WAL-PII-CCCD-027148003240",
    )
    .unwrap();
    fs::write(
        s.data_dir().unwrap().join("nexa.db-shm"),
        "SHM-PII-CCCD-027148003240",
    )
    .unwrap();

    // Per-tool & per-workflow YAML config under <config_dir>/tools/**
    let wf_cfg_dir = s
        .tool_workflow_config_dir("hssk", "health-checkup")
        .unwrap();
    fs::create_dir_all(&wf_cfg_dir).unwrap();
    fs::write(wf_cfg_dir.join("mapping.yaml"), "col: field\n").unwrap();

    let tool_cfg_dir = s.tool_config_dir("excel-clean").unwrap();
    fs::create_dir_all(&tool_cfg_dir).unwrap();
    fs::write(tool_cfg_dir.join("rules.yml"), "trim: true\n").unwrap();

    // Nested per-tool run directory with events.jsonl + payloads/ + search_response_*.json
    let run_dir = s.tool_output_dir("hssk").unwrap().join("run-20261205");
    fs::create_dir_all(run_dir.join("payloads")).unwrap();
    fs::write(run_dir.join("payloads/row_2.json"), "{\"pii\":true}").unwrap();
    fs::write(run_dir.join("search_response_row_2.json"), "{\"pii\":true}").unwrap();
    fs::write(run_dir.join("events.jsonl"), "{\"id\":\"PATIENT-123\"}\n").unwrap();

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

    let zip_default = dir.path().join("bundle_default.zip");
    build_support_bundle(&s, &zip_default, false, Some(json!({"language": "vi"}))).unwrap();
    let (names, blob) = read_zip(&zip_default);
    let blob_str = String::from_utf8_lossy(&blob);

    assert!(names.contains(&"snapshot.json".to_string()));
    assert!(names.contains(&"logs/nexa.log".to_string()));
    assert!(names.contains(&"logs/nexa.log.1".to_string()));
    assert!(names.contains(&"config/tools/hssk/health-checkup/mapping.yaml".to_string()));
    assert!(names.contains(&"config/tools/excel-clean/rules.yml".to_string()));
    assert!(!names.iter().any(|n| n.contains("events.jsonl")));
    assert!(!names.iter().any(|n| n.contains("secret")
        || n.contains("token")
        || n.contains("profile")
        || n.contains("nexa.db")
        || n.contains("payload")
        || n.contains("search_response")));
    assert!(!blob_str.contains(&jwt));
    assert!(!blob_str.contains("topsecret"));
    assert!(!blob_str.contains("0976123456"));
    assert!(!blob_str.contains("super-secret-token"));
    assert!(!blob_str.contains("027148003240"));
    assert!(!blob_str.contains("PATIENT-123"));

    let zip_with_events = dir.path().join("bundle_events.zip");
    build_support_bundle(&s, &zip_with_events, true, None).unwrap();
    let (names_ev, blob_ev) = read_zip(&zip_with_events);
    assert!(names_ev.contains(&"events.jsonl".to_string()));
    assert!(String::from_utf8_lossy(&blob_ev).contains("PATIENT-123"));
}

#[test]
fn drift_tracker_emits_once_per_endpoint() {
    let mut tracker = DriftTracker::new();
    let mut emitted = Vec::new();

    for _ in 0..3 {
        if let Some(ev) = tracker.record_if_new("/api/v1/mock/items", "unexpected keys") {
            emitted.push(ev);
        }
    }
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].code, Some(MessageCode::LogDrift));
    assert_eq!(emitted[0].level, LogLevel::Warning);
    assert_eq!(
        emitted[0].params.get("endpoint").and_then(Value::as_str),
        Some("/api/v1/mock/items")
    );
}

#[tokio::test]
async fn updater_semver_and_fail_closed_download() {
    assert_eq!(GITHUB_REPO, "haikbvn/hssk-tools");
    assert_eq!(
        LATEST_RELEASE_URL,
        "https://api.github.com/repos/haikbvn/hssk-tools/releases/latest"
    );
    assert_eq!(
        RELEASES_PAGE_URL,
        "https://github.com/haikbvn/hssk-tools/releases"
    );

    assert_eq!(parse_version("v2.0.0").unwrap().to_string(), "2.0.0");
    assert!(is_newer("v2.0.0", "2.0.0-alpha.1"));
    assert!(!is_newer("2.0.0-alpha.1", "2.0.0"));

    let payload = json!({
        "tag_name": "v2.0.0",
        "html_url": "https://github.com/haikbvn/hssk-tools/releases/tag/v2.0.0",
        "assets": [
            {
                "name": "Nexa-2.0.0-apple-silicon.dmg",
                "browser_download_url": "https://github.com/haikbvn/hssk-tools/releases/download/v2.0.0/arm.dmg",
                "size": 100,
                "digest": "sha256:abcd"
            }
        ]
    });
    let parsed = extract_release_info(&payload).unwrap();
    assert_eq!(
        select_asset(&parsed.assets, "macos", "aarch64")
            .unwrap()
            .name,
        "Nexa-2.0.0-apple-silicon.dmg"
    );

    let expected_ua = format!("nexa/{}", nexa_platform::crate_version());
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/releases/latest"))
        .and(header("accept", "application/vnd.github+json"))
        .and(header("user-agent", expected_ua.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(payload))
        .expect(1)
        .mount(&server)
        .await;
    let info = fetch_release_info(Some(&format!("{}/releases/latest", server.uri())))
        .await
        .unwrap();
    assert_eq!(info.tag, "v2.0.0");

    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let content = vec![b'x'; 64 * 1024];
    let digest = sha256_hex(&content);
    Mock::given(method("GET"))
        .and(path("/dl/ok.dmg"))
        .and(header("user-agent", expected_ua.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(content.clone()))
        .mount(&server)
        .await;

    let asset = Asset {
        name: "app.dmg".into(),
        url: format!("{}/dl/ok.dmg", server.uri()),
        size: content.len() as u64,
        sha256: Some(digest),
    };
    let downloaded = download_asset(
        &asset,
        &settings,
        Some(dir.path()),
        |_, _| {},
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&downloaded).unwrap(), content);

    let bad_sha = Asset {
        sha256: Some("0".repeat(64)),
        ..asset
    };
    assert!(matches!(
        download_asset(
            &bad_sha,
            &settings,
            Some(dir.path()),
            |_, _| {},
            CancellationToken::new()
        )
        .await
        .unwrap_err(),
        UpdateDownloadError::ChecksumMismatch
    ));
}

#[test]
fn events_render_en_matches_33_kept_golden_messages_and_pruned_login_codes() {
    // Verify pruned MessageCode variants are no longer deserializable
    assert!(serde_json::from_value::<MessageCode>(json!("LOGIN_WAITING")).is_err());
    assert!(serde_json::from_value::<MessageCode>(json!("LOGIN_TOKEN_CAPTURED")).is_err());

    let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/vi_messages_golden.json");
    let raw = fs::read_to_string(&golden_path).expect("golden fixture must exist");
    let doc: Value = serde_json::from_str(&raw).expect("valid golden json");

    let statuses = doc["statuses"]
        .as_object()
        .expect("golden fixture must contain statuses map");
    assert_eq!(statuses.len(), 11);

    for (key, entry) in statuses {
        let status: RowStatus = serde_json::from_value(Value::String(key.clone()))
            .unwrap_or_else(|e| panic!("missing RowStatus variant for {key}: {e}"));
        let expected_en = entry["en"].as_str().expect("status en string");
        assert_eq!(render_status_en(status), expected_en, "mismatch for {key}");
    }
    assert_eq!(
        render_status_en(Status::PendingVerify),
        "Needs verification"
    );

    let messages = doc["messages"]
        .as_object()
        .expect("golden fixture must contain messages map");

    let who = "Nguyễn Thị Hoa";
    let q = "'027148003240'";
    let cases = [
        ("row_created_bare", Msg::new(MessageCode::RowCreated)),
        (
            "row_created_who",
            Msg::new(MessageCode::RowCreated).with("who", who),
        ),
        ("row_updated_bare", Msg::new(MessageCode::RowUpdated)),
        (
            "row_updated_who",
            Msg::new(MessageCode::RowUpdated).with("who", who),
        ),
        ("row_deleted_bare", Msg::new(MessageCode::RowDeleted)),
        (
            "row_deleted_who",
            Msg::new(MessageCode::RowDeleted).with("who", who),
        ),
        ("row_dryrun_bare", Msg::new(MessageCode::RowDryRun)),
        (
            "row_dryrun_who",
            Msg::new(MessageCode::RowDryRun).with("who", who),
        ),
        (
            "row_created_no_rid",
            Msg::new(MessageCode::RowCreated)
                .with("who", who)
                .with("no_record_id", true),
        ),
        (
            "row_created_bare_no_rid",
            Msg::new(MessageCode::RowCreated).with("no_record_id", true),
        ),
        ("row_already", Msg::new(MessageCode::RowAlreadyProcessed)),
        ("row_id_blank", Msg::new(MessageCode::RowIdBlank)),
        (
            "row_recordid_blank",
            Msg::new(MessageCode::RowRecordIdBlank),
        ),
        (
            "row_coercion_error",
            Msg::new(MessageCode::RowCoerceError)
                .with_detail("'Tuổi': cannot parse 'abc' as int (bad)"),
        ),
        (
            "row_fetch_detail",
            Msg::new(MessageCode::RowFetchDetailFailed).with_detail("HTTP 404"),
        ),
        (
            "row_no_patient",
            Msg::new(MessageCode::RowNoPatient).with("query", q),
        ),
        (
            "row_multi_match",
            Msg::new(MessageCode::RowMultiMatch)
                .with("count", "2")
                .with("query", q),
        ),
        (
            "row_multi_match_skip",
            Msg::new(MessageCode::RowMultiMatch)
                .with("count", "2")
                .with("query", q)
                .with("skipping", true),
        ),
        (
            "row_match_no_pid",
            Msg::new(MessageCode::RowMatchNoPatientId).with("query", q),
        ),
        (
            "coerce_cannot_parse",
            Msg::new(MessageCode::CoerceCannotParse)
                .with("col", "'Tuổi'")
                .with("value", "'abc'")
                .with("type", "int")
                .with_detail("invalid"),
        ),
        (
            "coerce_range_warn",
            Msg::new(MessageCode::CoerceRange)
                .with("target", "Mạch")
                .with("value", "250")
                .with("lo", "30")
                .with("hi", "200"),
        ),
        (
            "coerce_date_before",
            Msg::new(MessageCode::CoerceDateBefore)
                .with("finish", "17/06/2026")
                .with("start", "18/06/2026"),
        ),
        (
            "coerce_missing_required",
            Msg::new(MessageCode::CoerceMissingRequired).with("col", "'Mã định danh'"),
        ),
        (
            "file_missing_columns",
            Msg::new(MessageCode::FileMissingColumns)
                .with("name", "foo.xlsx")
                .with("missing", json!(["Mã hồ sơ"]))
                .with("headers", json!(["A", "B"])),
        ),
        (
            "file_duplicate_columns",
            Msg::new(MessageCode::FileDuplicateColumns)
                .with("name", "foo.xlsx")
                .with("dups", json!(["X"])),
        ),
        (
            "coerce_unmapped",
            Msg::new(MessageCode::LogUnmappedColumns)
                .with("n", "2")
                .with("cols", "'A', 'B'"),
        ),
        (
            "log_first_search",
            Msg::new(MessageCode::LogFirstSearchSaved),
        ),
        (
            "log_retry",
            Msg::new(MessageCode::LogRetry)
                .with("delay", "2.5")
                .with("attempt", "3"),
        ),
        (
            "log_no_record_id",
            Msg::new(MessageCode::LogNoRecordId).with("row", "5"),
        ),
        (
            "log_ledger_corrupt",
            Msg::new(MessageCode::LogLedgerCorrupt).with("n", "3"),
        ),
        (
            "log_saved_search",
            Msg::new(MessageCode::LogSearchSavedRow)
                .with("row", "5")
                .with("filename", "search_response_row_5.json"),
        ),
        (
            "log_unmapped",
            Msg::new(MessageCode::LogUnmappedColumns)
                .with("n", "2")
                .with("cols", "'A', 'B'"),
        ),
        (
            "log_token_short",
            Msg::new(MessageCode::LogTokenShort)
                .with("needed", "10")
                .with("left", "5"),
        ),
    ];

    assert_eq!(cases.len(), 33);
    for (label, msg) in cases {
        let expected = messages[label]["raw"]
            .as_str()
            .unwrap()
            .trim_start_matches("⚠ ");
        assert_eq!(render_en(&msg), expected, "render_en mismatch for {label}");
    }

    assert_eq!(
        render_en(&Msg::new(MessageCode::RowPendingVerify)),
        "a previous run was interrupted while sending this row — verify on the website whether the record exists, then re-run with --retry-pending to send it"
    );
    assert_eq!(
        render_en(
            &Msg::new(MessageCode::RowPayloadInvalid)
                .with_detail("medicalRecordInfo.symptomss: Extra inputs")
        ),
        "payload failed validation: medicalRecordInfo.symptomss: Extra inputs"
    );
    assert_eq!(
        render_log_en(
            &LogEvent::new(Some(MessageCode::LogDrift)).with("endpoint", "/api/v1/mock/search")
        ),
        "server response from /api/v1/mock/search was not recognised — the site's API may have changed; dry-run and check the results before committing"
    );

    assert_eq!(
        render_en(
            &Msg::new(MessageCode::RowFacilityMismatch)
                .with("excel", "99999")
                .with("account", "27084")
        ),
        "facility code in Excel ('99999') does not match signed-in account ('27084')"
    );

    // Param helper sanity checks
    let m = Msg::new(MessageCode::LogUnmappedColumns)
        .with("cols", json!(["A", "B"]))
        .with("flag", true);
    assert_eq!(param_joined_repr(&m.params, "cols"), "'A', 'B'");
    assert_eq!(param_text(&m.params, "flag"), "True");
    assert!(param_is_truthy(&m.params, "flag"));
    assert!(!param_is_truthy(&m.params, "missing"));
}

#[test]
fn http_throttle_env_ignores_nan_inf_negative_and_build_client_guards_timeouts() {
    let _guard = ENV_MUTEX.lock().unwrap();
    let bad_env = [
        ("NEXA_GUARD_REQUEST_DELAY", "NaN"),
        ("NEXA_GUARD_JITTER", "inf"),
        ("NEXA_GUARD_BACKOFF_BASE", "-1.5"),
        ("NEXA_GUARD_BACKOFF_CAP", "-inf"),
        ("NEXA_GUARD_CONNECT_TIMEOUT", "NaN"),
        ("NEXA_GUARD_READ_TIMEOUT", "infinity"),
    ];
    unsafe {
        for (k, v) in &bad_env {
            std::env::set_var(k, v);
        }
    }

    let fallback = HttpThrottleConfig::default();
    let loaded = HttpThrottleConfig::from_env_with_prefix("NEXA_GUARD", &fallback);

    unsafe {
        for (k, _) in &bad_env {
            std::env::remove_var(k);
        }
    }

    assert_eq!(loaded, fallback);

    // Invalid/extreme timeout values must fall back to defaults without panicking
    assert!(build_http_client(None, f64::NAN, f64::INFINITY).is_ok());
    assert!(build_http_client(None, -5.0, f64::NEG_INFINITY).is_ok());
    assert!(build_http_client(None, 1e300, 1e300).is_ok());
}

#[test]
fn write_atomic_concurrent_calls_do_not_collide() {
    let dir = tempdir().unwrap();
    let mut handles = Vec::new();
    for i in 0..8 {
        let target = dir.path().join(format!("file_{i}.txt"));
        handles.push(std::thread::spawn(move || {
            for iter in 0..10 {
                let payload = format!("worker-{i}-iter-{iter}");
                write_atomic(&target, payload.as_bytes(), false).unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    for i in 0..8 {
        let target = dir.path().join(format!("file_{i}.txt"));
        assert_eq!(
            fs::read_to_string(target).unwrap(),
            format!("worker-{i}-iter-9")
        );
    }
}
