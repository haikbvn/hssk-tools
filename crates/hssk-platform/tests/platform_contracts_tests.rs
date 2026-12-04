use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zip::ZipArchive;

use hssk_platform::CancellationToken;
use hssk_platform::api::adapters::{
    DriftTracker, extract_patient_ref, extract_record_id, find_patient_list,
};
use hssk_platform::config::Settings;
use hssk_platform::events::{
    LogEvent, LogLevel, MessageCode, Msg, RowStatus, Status, param_is_truthy, param_joined_repr,
    param_text, render_en, render_log_en, render_status_en,
};
use hssk_platform::lock::SingleInstanceLock;
use hssk_platform::logging::redact_secrets;
use hssk_platform::maintenance::{find_old_runs, purge_runs};
use hssk_platform::support_bundle::build_support_bundle;
use hssk_platform::ui_settings::{
    DEFAULT_MODULE_ID, Language, RECENT_FILES_LIMIT, RunMode, ThemePreference, UiSettings,
};
use hssk_platform::updater::{
    Asset, UpdateDownloadError, download_asset, extract_release_info, fetch_release_info, is_newer,
    parse_version, select_asset,
};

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

#[test]
fn settings_paths_are_module_agnostic_and_include_db_and_module_dir() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    assert_eq!(settings.db_file().unwrap(), dir.path().join("data/hssk.db"));
    assert_eq!(
        settings.module_config_dir("medical-history").unwrap(),
        dir.path().join("cfg/modules/medical-history")
    );
    assert!(settings.module_config_dir("../escape").is_err());
    assert!(settings.module_config_dir("").is_err());
    assert_ne!(
        settings.run_lock_file().unwrap(),
        settings.gui_lock_file().unwrap()
    );
}

#[test]
fn ui_settings_json_round_trip_corrupt_backup_and_default_module_id() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    let mut ui = UiSettings::load(&settings).unwrap();
    assert_eq!(ui.language, Language::Vi);
    assert_eq!(ui.last_module_id, DEFAULT_MODULE_ID);
    assert_eq!(ui.last_module_id, "health-checkup");
    assert_eq!(ui.mode, RunMode::Create);
    assert!(ui.dry_run);
    assert_eq!(ui.theme, ThemePreference::System);
    assert!(!ui.sidebar_collapsed);
    assert!(!ui.results_split_view);

    ui.language = Language::En;
    ui.last_username = Some("admin_99_1".to_string());
    ui.terms_accepted = true;
    ui.last_module_id = "medical-history".to_string();
    ui.mode = RunMode::Update;
    ui.theme = ThemePreference::Dark;
    ui.sidebar_collapsed = true;
    ui.results_split_view = true;
    for i in 0..8 {
        ui.push_recent_file(format!("/tmp/file_{i}.xlsx"));
    }
    assert_eq!(ui.recent_files.len(), RECENT_FILES_LIMIT);
    assert_eq!(ui.recent_files[0], "/tmp/file_7.xlsx");

    ui.save(&settings).unwrap();
    let reloaded = UiSettings::load(&settings).unwrap();
    assert_eq!(reloaded.language, Language::En);
    assert_eq!(reloaded.last_username.as_deref(), Some("admin_99_1"));
    assert!(reloaded.terms_accepted);
    assert_eq!(reloaded.last_module_id, "medical-history");
    assert_eq!(reloaded.mode, RunMode::Update);
    assert_eq!(reloaded.recent_files.len(), RECENT_FILES_LIMIT);
    assert_eq!(reloaded.theme, ThemePreference::Dark);
    assert!(reloaded.sidebar_collapsed);
    assert!(reloaded.results_split_view);

    let json_text = fs::read_to_string(settings.ui_settings_file().unwrap()).unwrap();
    assert!(!json_text.contains("password"));
    assert!(!json_text.contains("access_token"));
    assert!(json_text.contains("\"theme\": \"dark\""));

    // Verify Light preference round-trip as well
    ui.theme = ThemePreference::Light;
    ui.sidebar_collapsed = false;
    ui.results_split_view = false;
    ui.save(&settings).unwrap();
    let reloaded_light = UiSettings::load(&settings).unwrap();
    assert_eq!(reloaded_light.theme, ThemePreference::Light);
    assert!(!reloaded_light.sidebar_collapsed);
    assert!(!reloaded_light.results_split_view);
    let light_json = fs::read_to_string(settings.ui_settings_file().unwrap()).unwrap();
    assert!(light_json.contains("\"theme\": \"light\""));

    // Legacy JSON omitting theme, sidebar_collapsed, and results_split_view deserializes cleanly
    let legacy_json = json!({
        "language": "en",
        "last_username": "legacy_user",
        "terms_accepted": true,
        "last_module_id": "medical-history",
        "mode": "delete",
        "dry_run": false,
        "splitter_ratio": 0.42
    });
    let ui_path = settings.ui_settings_file().unwrap();
    fs::write(&ui_path, legacy_json.to_string()).unwrap();
    let legacy = UiSettings::load(&settings).unwrap();
    assert_eq!(legacy.language, Language::En);
    assert_eq!(legacy.last_username.as_deref(), Some("legacy_user"));
    assert_eq!(legacy.mode, RunMode::Delete);
    assert_eq!(legacy.splitter_ratio, 0.42);
    assert_eq!(legacy.theme, ThemePreference::System);
    assert!(!legacy.sidebar_collapsed);
    assert!(!legacy.results_split_view);

    // Corrupt ui-settings.json is moved to ui-settings.corrupt.json and defaults are returned
    fs::write(&ui_path, "{corrupt json").unwrap();
    let recovered = UiSettings::load(&settings).unwrap();
    assert_eq!(recovered.last_module_id, "health-checkup");
    assert!(!recovered.terms_accepted);
    assert_eq!(recovered.theme, ThemePreference::System);
    assert!(!recovered.sidebar_collapsed);
    assert!(!recovered.results_split_view);
    assert!(!ui_path.exists());
    let backup = ui_path.with_extension("corrupt.json");
    assert_eq!(fs::read_to_string(backup).unwrap(), "{corrupt json");
}

#[test]
fn single_instance_lock_and_maintenance_and_redact_secrets() {
    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("hssk-gui.lock");
    let lock1 = SingleInstanceLock::try_acquire(&lock_path).unwrap();
    assert!(lock1.is_some());
    assert!(
        SingleInstanceLock::try_acquire(&lock_path)
            .unwrap()
            .is_none()
    );
    drop(lock1);
    assert!(
        SingleInstanceLock::try_acquire(&lock_path)
            .unwrap()
            .is_some()
    );

    // Maintenance: only run-* directories older than retention_days are returned & purged
    let base = dir.path().join("output");
    let old_run = base.join("run-20200101");
    let unrelated = base.join("keep-me");
    fs::create_dir_all(&old_run).unwrap();
    fs::create_dir_all(&unrelated).unwrap();
    let future_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        + 10.0 * 86_400.0;
    let found = find_old_runs(&base, 5, Some(future_now));
    assert_eq!(found, vec![old_run.clone()]);
    assert_eq!(find_old_runs(&base, 0, Some(future_now)).len(), 0);
    assert_eq!(purge_runs(&found), 1);
    assert!(!old_run.exists());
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
    let s = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    let jwt = make_jwt(1_900_000_000);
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

    // Secrets directory (must NEVER enter support bundle)
    s.ensure_secrets_dir().unwrap();
    fs::write(s.token_file().unwrap(), "super-secret-token").unwrap();
    fs::write(s.profile_file().unwrap(), "{\"username\":\"u\"}").unwrap();

    // SQLite WAL files (must NEVER enter support bundle)
    fs::write(s.db_file().unwrap(), "SQLITE-PII-CCCD-027148003240").unwrap();
    fs::write(
        s.data_dir().unwrap().join("hssk.db-wal"),
        "WAL-PII-CCCD-027148003240",
    )
    .unwrap();
    fs::write(
        s.data_dir().unwrap().join("hssk.db-shm"),
        "SHM-PII-CCCD-027148003240",
    )
    .unwrap();

    // Per-module YAML config (safe to include)
    let mod_cfg_dir = s.module_config_dir("medical-history").unwrap();
    fs::create_dir_all(&mod_cfg_dir).unwrap();
    fs::write(mod_cfg_dir.join("mapping.yaml"), "col: field\n").unwrap();

    // Run directory with events.jsonl + payloads/ + search_response_*.json
    let run_dir = s.output_dir().unwrap().join("run-20261128");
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
    assert!(names.contains(&"logs/hssk.log".to_string()));
    assert!(names.contains(&"logs/hssk.log.1".to_string()));
    assert!(names.contains(&"config/modules/medical-history/mapping.yaml".to_string()));
    assert!(!names.iter().any(|n| n.contains("events.jsonl")));
    assert!(!names.iter().any(|n| n.contains("secret")
        || n.contains("token")
        || n.contains("profile")
        || n.contains("hssk.db")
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
fn adapters_and_drift_tracker_emit_once_per_endpoint() {
    let mut tracker = DriftTracker::new();
    let mut emitted = Vec::new();
    let mut drift_hits = Vec::new();

    // Located-but-empty is never drift
    let empty = find_patient_list(
        &json!({"data": {"items": []}}),
        Some(&mut |d| drift_hits.push(d.to_string())),
    );
    assert!(empty.is_empty());
    assert!(drift_hits.is_empty());

    // Unrecognized non-empty triggers drift callback, and DriftTracker deduplicates per endpoint
    for _ in 0..3 {
        let mut detail_msg = None;
        let _ = find_patient_list(
            &json!({"unexpected": "shape"}),
            Some(&mut |d| detail_msg = Some(d.to_string())),
        );
        if let Some(detail) = detail_msg
            && let Some(ev) = tracker.record_if_new("/api/v1/report/patient/search", &detail)
        {
            emitted.push(ev);
        }
    }
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].code, Some(MessageCode::LogDrift));
    assert_eq!(emitted[0].level, LogLevel::Warning);

    let (pid_bad, _) = extract_patient_ref(
        &json!({"junk": 1}),
        Some(&mut |d| drift_hits.push(d.to_string())),
    );
    assert!(pid_bad.is_none());
    assert_eq!(drift_hits.len(), 1);
    assert_eq!(
        extract_record_id(&json!({"data": {"medicalRecordId": 7}})),
        Some(json!(7))
    );
}

#[tokio::test]
async fn updater_semver_and_fail_closed_download() {
    assert_eq!(parse_version("v2.0.0").unwrap().to_string(), "2.0.0");
    assert!(is_newer("v2.0.0", "2.0.0-alpha.1"));
    assert!(!is_newer("2.0.0-alpha.1", "2.0.0"));

    let payload = json!({
        "tag_name": "v2.0.0",
        "html_url": "https://github.com/haikbvn/hssk-tools/releases/tag/v2.0.0",
        "assets": [
            {
                "name": "HSSK-Tools-2.0.0-apple-silicon.dmg",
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
        "HSSK-Tools-2.0.0-apple-silicon.dmg"
    );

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

    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let content = vec![b'x'; 64 * 1024];
    let digest = sha256_hex(&content);
    Mock::given(method("GET"))
        .and(path("/dl/ok.dmg"))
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
            &LogEvent::new(Some(MessageCode::LogDrift))
                .with("endpoint", "/api/v1/report/patient/search")
        ),
        "server response from /api/v1/report/patient/search was not recognised — the site's API may have changed; dry-run and check the results before committing"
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
