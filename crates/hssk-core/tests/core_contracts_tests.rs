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
use hssk_core::config::{EXAMPLE_MAPPING_YAML, EXAMPLE_UPDATE_MAPPING_YAML, Settings};
use hssk_core::errors::AuthError;
use hssk_core::events::{
    LogEvent, MessageCode, Msg, RowStatus, Status, render_en, render_log_en, render_status_en,
};
use hssk_core::lock::SingleInstanceLock;
use hssk_core::logging::redact_secrets;
use hssk_core::ui_settings::{
    Language, LegacyMigrationState, LegacyVal, RECENT_FILES_LIMIT, RunMode, UiSettings,
    apply_legacy_kv,
};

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
        "Authorization: Bearer abcDEF12345 token={jwt} phone=0976123456 phoneNumber=0988777666 {{\"username\":\"u\",\"password\":\"mySecret!\",\"otp\":\"012345\",\"access_token\":\"tok\",\"refresh_token\":\"ref\",\"phoneNumber\":\"0911222333\",\"captcha\":null}}"
    );
    let cleaned = redact_secrets(&raw);
    assert!(!cleaned.contains("abcDEF12345"));
    assert!(!cleaned.contains(&jwt));
    assert!(!cleaned.contains("mySecret!"));
    assert!(!cleaned.contains("012345"));
    assert!(!cleaned.contains("\"tok\""));
    assert!(!cleaned.contains("\"ref\""));
    assert!(!cleaned.contains("0976123456"));
    assert!(!cleaned.contains("0988777666"));
    assert!(!cleaned.contains("0911222333"));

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
fn ui_settings_corrupt_file_is_backed_up_and_legacy_qsettings_keys_migrate() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let ui_path = settings.ui_settings_file().unwrap();
    fs::create_dir_all(ui_path.parent().unwrap()).unwrap();
    fs::write(&ui_path, "{corrupt json").unwrap();

    let loaded = UiSettings::load(&settings).unwrap();
    assert!(!loaded.terms_accepted);
    assert!(!ui_path.exists());
    let backup = ui_path.with_extension("corrupt.json");
    assert!(backup.exists());
    assert_eq!(fs::read_to_string(backup).unwrap(), "{corrupt json");

    // Legacy QSettings migration mapping (covering Python settings.py keys)
    let mut out = UiSettings::default();
    let mut state = LegacyMigrationState::default();
    apply_legacy_kv(
        &mut out,
        &mut state,
        "language",
        &LegacyVal::String("en".into()),
    );
    apply_legacy_kv(
        &mut out,
        &mut state,
        "terms_accepted",
        &LegacyVal::Bool(true),
    );
    // Deprecated legal.accepted=false must not override explicit terms_accepted=true
    apply_legacy_kv(
        &mut out,
        &mut state,
        "legal.accepted",
        &LegacyVal::Bool(false),
    );
    apply_legacy_kv(&mut out, &mut state, "delay", &LegacyVal::Float(f64::NAN));
    assert_eq!(out.delay, 1.0);
    apply_legacy_kv(&mut out, &mut state, "delay", &LegacyVal::Float(2.5));
    apply_legacy_kv(&mut out, &mut state, "limit", &LegacyVal::Int(50));
    apply_legacy_kv(&mut out, &mut state, "dry_run", &LegacyVal::Bool(false));
    apply_legacy_kv(
        &mut out,
        &mut state,
        "check_updates",
        &LegacyVal::Bool(false),
    );
    apply_legacy_kv(&mut out, &mut state, "auto_purge", &LegacyVal::Bool(true));
    apply_legacy_kv(
        &mut out,
        &mut state,
        "mode",
        &LegacyVal::String("delete".into()),
    );
    // Legacy update_mode=true must not override explicit mode="delete"
    apply_legacy_kv(&mut out, &mut state, "update_mode", &LegacyVal::Bool(true));
    apply_legacy_kv(
        &mut out,
        &mut state,
        "last_file",
        &LegacyVal::String("/tmp/latest.xlsx".into()),
    );
    apply_legacy_kv(
        &mut out,
        &mut state,
        "recent_files",
        &LegacyVal::String(
            r#"["/a.xlsx","/b.xlsx","/a.xlsx","/c.xlsx","/d.xlsx","/e.xlsx","/f.xlsx"]"#.into(),
        ),
    );

    assert_eq!(out.language, Language::En);
    assert!(out.terms_accepted);
    assert_eq!(out.delay, 2.5);
    assert_eq!(out.limit, 50);
    assert!(!out.dry_run);
    assert!(!out.check_updates);
    assert!(out.auto_purge);
    assert_eq!(out.mode, RunMode::Delete);
    assert_eq!(out.last_file.as_deref(), Some("/tmp/latest.xlsx"));
    assert_eq!(
        out.recent_files,
        vec!["/a.xlsx", "/b.xlsx", "/c.xlsx", "/d.xlsx", "/e.xlsx"]
    );

    // Fallback update_mode=true when mode is absent or blank
    let mut fallback = UiSettings::default();
    let mut fb_state = LegacyMigrationState::default();
    apply_legacy_kv(
        &mut fallback,
        &mut fb_state,
        "mode",
        &LegacyVal::String(String::new()),
    );
    apply_legacy_kv(
        &mut fallback,
        &mut fb_state,
        "update_mode",
        &LegacyVal::Bool(true),
    );
    apply_legacy_kv(
        &mut fallback,
        &mut fb_state,
        "legal.accepted",
        &LegacyVal::Bool(true),
    );
    assert_eq!(fallback.mode, RunMode::Update);
    assert!(fallback.terms_accepted);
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
    assert_eq!(messages.len(), 35);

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
        ("login_waiting", Msg::new(MessageCode::LoginWaiting)),
        ("login_captured", Msg::new(MessageCode::LoginTokenCaptured)),
    ];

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
}

#[test]
fn parity_fixtures_deserialize_into_core_event_types() {
    #[derive(serde::Deserialize)]
    struct CoercedRowFixture {
        row_index: usize,
        errors: Vec<Msg>,
        warnings: Vec<Msg>,
    }

    let coerced_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/parity/coerced_create.json");
    let coerced_raw = fs::read_to_string(&coerced_path).expect("coerced_create.json must exist");
    let rows: Vec<CoercedRowFixture> =
        serde_json::from_str(&coerced_raw).expect("coerced_create.json must deserialize into Msg");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].row_index, 2);
    assert_eq!(
        render_en(&rows[1].warnings[0]),
        "pulse=250 outside expected range 30–220"
    );
    assert_eq!(
        render_en(&rows[2].errors[0]),
        "'Mạch': cannot parse 'abc' as int (could not convert string to float: 'abc')"
    );
    assert_eq!(
        render_en(&rows[2].errors[1]),
        "finishExaminationDate (19/06/2026 08:00:00) is before examinationDate (19/06/2026 09:00:00)"
    );

    #[derive(serde::Deserialize)]
    struct EventJsonlLine {
        status: Status,
        message: String,
        codes: Vec<Msg>,
    }

    let events_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/parity/sample_report/events.jsonl");
    let events_raw = fs::read_to_string(&events_path).expect("events.jsonl must exist");
    let lines: Vec<EventJsonlLine> = events_raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("events.jsonl line must deserialize"))
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].status, Status::Created);
    assert_eq!(render_en(&lines[0].codes[0]), lines[0].message);
    assert_eq!(lines[1].status, Status::PendingVerify);
    assert_eq!(render_en(&lines[1].codes[0]), lines[1].message);
}

#[test]
fn mapping_seeders_create_missing_files_without_overwriting_existing() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

    let mapping_path = settings.ensure_mapping_file().unwrap();
    let overlay_path = settings.ensure_update_overlay_file().unwrap();
    assert_eq!(mapping_path, settings.mapping_file().unwrap());
    assert_eq!(overlay_path, settings.update_overlay_file().unwrap());
    assert_eq!(
        fs::read_to_string(&mapping_path).unwrap(),
        EXAMPLE_MAPPING_YAML
    );
    assert_eq!(
        fs::read_to_string(&overlay_path).unwrap(),
        EXAMPLE_UPDATE_MAPPING_YAML
    );

    fs::write(&mapping_path, "custom: mapping\n").unwrap();
    fs::write(&overlay_path, "custom: overlay\n").unwrap();

    settings.ensure_mapping_file().unwrap();
    settings.ensure_update_overlay_file().unwrap();
    assert_eq!(
        fs::read_to_string(&mapping_path).unwrap(),
        "custom: mapping\n"
    );
    assert_eq!(
        fs::read_to_string(&overlay_path).unwrap(),
        "custom: overlay\n"
    );
}
