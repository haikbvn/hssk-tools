//! Integration tests for `nexa-tool-hssk` services (`ModuleRegistry`, `HsskMappingService`,
//! `HsskValidationService`, `HsskSessionService`, `HsskBatchService`, `HsskAutofillService`,
//! `HsskExportPresetService`, `HsskToolRuntime`, and `HsskTool`).

use std::fs;
use std::path::Path;
use std::sync::Arc;

use calamine::{Data, Reader, open_workbook_auto};
use serde_json::{Map, Value, json};
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use nexa_platform::config::AppSettings;
use nexa_platform::errors::{MappingResolveError, NexaError, StorageError};
use nexa_platform::events::{Language, MessageCode, Msg};
use nexa_platform::secrets::{Credentials, InMemorySecretStore, OtpCode, TokenData};
use nexa_platform::storage::{
    PENDING_ERR_UNCERTAIN_5XX, PendingMutationOutcome, SqliteStore, StateStore, ledger_namespace,
};
use nexa_sdk::{AuthRequirement, NexaTool, ToolAuthStatus, ToolCategory, ToolContext, ToolIcon};
use nexa_tool_hssk::catalogs::{
    CATALOG_KEY_EXAM_OBJECTS, CATALOG_KEY_JOBS, CATALOG_KEY_PROVINCES_NEW, CATALOG_KEY_WARDS_NEW,
};
use nexa_tool_hssk::health_checkup::api::{
    EXAM_OBJECT_PATH, JOBS_PATH, PROVINCES_NEW_PATH, TYPE_EXAM_PATH,
};
use nexa_tool_hssk::patient::SEARCH_PATH;
use nexa_tool_hssk::{
    BatchMode, BatchOperation, BatchRunRequest, CATALOG_KEY_EXAM_TYPES, Callbacks,
    CatalogSyncStatus, ClinicalModule, DEFAULT_MODULE_ID, ExecutionMode, FacilityReadiness,
    FacilitySource, HSSK_PROFILE_METADATA_KEY, HSSK_TOKEN_SECRET_KEY, HSSK_TOOL_ID,
    HealthCheckupModule, HsskApiClient, HsskAutofillService, HsskBatchService, HsskConfig,
    HsskExportPresetService, HsskMappingService, HsskSessionService, HsskTool, HsskToolRuntime,
    HsskValidationService, MEDICAL_RECORDS_GET_ALL_PATH, MappingConfig, MappingSource,
    ModuleCapabilities, ModuleRegistry, NavGroup, OFFICIAL_FACILITY_COLUMN_HEADER,
    PendingCheckAbort, PendingResolution, PortalCheckStatus, ProfileData, ProfileOutcome,
    RecordSchema, RunLock, SigninOutcome, TemplateCatalogOptions, TemplateMode, TemplateOptions,
    check_facility_readiness, default_autofilled_output_path, hssk_vault, make_template, read_rows,
    resolve_facility_id,
};

const HC_LEDGER_NS: &str = "hssk:health-checkup";

#[tokio::test]
async fn pending_review_checks_only_read_routes_and_requires_complete_matches() {
    let server = MockServer::start().await;
    let temp = tempdir().unwrap();
    let settings = AppSettings::with_dirs(temp.path().join("data"), temp.path().join("cfg"));
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let secrets = Arc::new(InMemorySecretStore::default());
    hssk_vault(&settings, secrets.clone())
        .save_json_secret(
            HSSK_TOKEN_SECRET_KEY,
            &TokenData::from_token("synthetic", None),
        )
        .unwrap();
    let runtime = HsskToolRuntime::new(
        ToolContext {
            settings: settings.clone(),
            store: store.clone(),
            secrets,
        },
        make_fast_config(&server.uri()),
    );
    let rows = [
        ("unique", "07/12/2026"),
        ("no-match", "2026-12-07"),
        ("no-patient", "2026-12-07"),
        ("blank-has-record", ""),
        ("blank-empty", ""),
        ("bad-date", "unknown"),
        ("no-patient-id", "2026-12-07"),
        ("partial", "2026-12-07"),
        ("multiple", "2026-12-07"),
        ("missing-exam-date", "2026-12-07"),
        ("malformed-search", "2026-12-07"),
        ("malformed-records", ""),
        ("one-based", "2026-12-07"),
        ("contradictory-total", ""),
    ];
    for (index, (id, date)) in rows.iter().enumerate() {
        store
            .mark_pending(HC_LEDGER_NS, &format!("{id}|{date}"), index as f64)
            .unwrap();
    }
    let before = store.list_pending(HC_LEDGER_NS).unwrap();
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .respond_with(|request: &Request| {
            let body: Value = request.body_json().unwrap();
            let id = body["identification"].as_str().unwrap();
            let body = match id {
                "no-patient" => json!({"data": {"content": [], "totalElements": 0}}),
                "no-patient-id" => json!({"data": {"content": [{"identification": id}]}}),
                "malformed-search" => json!({"data": {"content": [null]}}),
                _ => json!({"data": {"content": [{"patientId": id, "identification": id}]}}),
            };
            ResponseTemplate::new(200).set_body_json(body)
        })
        .expect(rows.len() as u64 - 1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .respond_with(|request: &Request| {
            let body: Value = request.body_json().unwrap();
            let id = body["patientId"].as_str().unwrap();
            let record = json!({"medicalRecordId": 41, "examinationDate": "2026-12-06T18:00:00Z"});
            let body = match id {
                "no-match" => json!([{"medicalRecordId": 42, "examinationDate": "2026-12-08"}]),
                "blank-empty" => json!({"content": [], "totalElements": 0, "last": true}),
                "partial" => json!({"content": [record], "totalElements": 100, "last": true}),
                "multiple" => {
                    json!([record, {"medicalRecordId": 42, "examinationDate": "2026-12-07"}])
                }
                "missing-exam-date" => json!([{"medicalRecordId": 42}]),
                "malformed-records" => json!({"data": {"content": "unexpected"}}),
                "one-based" if body["page"] == 0 => json!({"content": [], "last": true}),
                "contradictory-total" => {
                    json!({"content": [], "totalPages": 0, "totalElements": 2})
                }
                _ => json!([record]),
            };
            ResponseTemplate::new(200).set_body_json(body)
        })
        .expect((rows.len() - 3) as u64)
        .mount(&server)
        .await;

    let review = runtime.pending_review_service();
    let lock = RunLock::acquire_for_tool(&settings, HSSK_TOOL_ID).unwrap();
    assert!(matches!(
        review
            .verify_pending_online(DEFAULT_MODULE_ID, None, CancellationToken::new())
            .await,
        Err(NexaError::AlreadyRunning)
    ));
    assert!(matches!(
        runtime
            .batch_service()
            .clear_pending_entry(DEFAULT_MODULE_ID, "unique|07/12/2026"),
        Err(NexaError::AlreadyRunning)
    ));
    drop(lock);

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let stopped = review
        .verify_pending_online(DEFAULT_MODULE_ID, None, cancelled)
        .await
        .unwrap();
    assert_eq!(stopped.aborted_reason, Some(PendingCheckAbort::Cancelled));
    assert!(
        stopped
            .items
            .iter()
            .all(|item| item.portal_status == PortalCheckStatus::Unchecked)
    );

    let report = review
        .verify_pending_online(DEFAULT_MODULE_ID, Some(0.0), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(report.aborted_reason, None);
    assert_eq!(report.items.len(), rows.len());
    for item in report.items {
        match item.identifier.as_str() {
            "unique" | "one-based" => assert!(matches!(
                item.portal_status,
                PortalCheckStatus::FoundUnique { record_id: Some(ref record), ref exam_date_ymd, .. }
                    if record == "41" && exam_date_ymd == "2026-12-07"
            )),
            "no-patient" => assert!(matches!(
                item.portal_status,
                PortalCheckStatus::NotFoundOnDate {
                    patient_id: None,
                    ..
                }
            )),
            "blank-empty" => assert!(matches!(
                item.portal_status,
                PortalCheckStatus::NotFoundOnDate {
                    exam_date_ymd: None,
                    total_records_checked: 0,
                    ..
                }
            )),
            "no-match" => assert!(matches!(
                item.portal_status,
                PortalCheckStatus::NotFoundOnDate {
                    total_records_checked: 1,
                    ..
                }
            )),
            _ => assert!(
                matches!(
                    item.portal_status,
                    PortalCheckStatus::AmbiguousOrIncomplete { .. }
                ),
                "{item:?}"
            ),
        }
    }
    assert_eq!(store.list_pending(HC_LEDGER_NS).unwrap(), before);
    let requests = server.received_requests().await.unwrap();
    assert!(requests.iter().all(|request| {
        matches!(
            request.url.path(),
            SEARCH_PATH | MEDICAL_RECORDS_GET_ALL_PATH
        )
    }));
}

#[test]
fn pending_review_skips_changed_attempts_and_resolves_selected_snapshot() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let batch = HsskBatchService::with_store(
        settings,
        HsskConfig::default(),
        ModuleRegistry::with_builtin_modules(),
        store.clone(),
    );
    for key in ["changed|", "resolve|", "retry|"] {
        store.mark_pending(HC_LEDGER_NS, key, 1.0).unwrap();
    }
    let before = batch.list_pending_ledger(DEFAULT_MODULE_ID).unwrap();
    store
        .mark_pending_with_meta(
            HC_LEDGER_NS,
            "changed|",
            Some("retry-run"),
            Some(PENDING_ERR_UNCERTAIN_5XX),
            2.0,
        )
        .unwrap();

    let report = batch
        .apply_pending_resolutions(
            DEFAULT_MODULE_ID,
            &[
                (before[0].clone(), PendingResolution::AllowRetry),
                (
                    before[1].clone(),
                    PendingResolution::MarkDone {
                        entity_id: None,
                        record_id: Some("44".into()),
                    },
                ),
                (before[2].clone(), PendingResolution::AllowRetry),
            ],
        )
        .unwrap();
    assert_eq!(report.applied, 2);
    assert_eq!(report.stale, 1);
    assert!(report.failure.is_none());
    assert_eq!(batch.pending_ledger_count(DEFAULT_MODULE_ID).unwrap(), 1);
    assert_eq!(store.get_state(HC_LEDGER_NS, "retry|").unwrap(), None);
    assert_eq!(
        store
            .lookup_record_id(HC_LEDGER_NS, "resolve|")
            .unwrap()
            .as_deref(),
        Some("44")
    );
    assert_eq!(
        batch
            .clear_pending_entry(DEFAULT_MODULE_ID, "resolve|")
            .unwrap(),
        PendingMutationOutcome::NotPending
    );
}

fn make_fast_config(base_url: &str) -> HsskConfig {
    let mut cfg = HsskConfig {
        base_url: base_url.to_string(),
        ..HsskConfig::default()
    };
    cfg.http.request_delay = 0.0;
    cfg.http.jitter = 0.0;
    cfg.http.max_retries = 0;
    cfg.http.backoff_base = 0.0;
    cfg.http.backoff_cap = 0.0;
    cfg
}

fn write_autofill_xlsx(path: &Path, rows: &[(&str, &str, Option<i64>, Option<&str>)]) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
        .unwrap();
    ws.write_string(0, 1, "Ngày khám*").unwrap();
    ws.write_string(0, 2, "Mạch (lần/phút)").unwrap();
    ws.write_string(0, 3, "Mã hồ sơ").unwrap();

    for (idx, (id, date, pulse, rid)) in rows.iter().enumerate() {
        let r = (idx + 1) as u32;
        ws.write_string(r, 0, *id).unwrap();
        ws.write_string(r, 1, *date).unwrap();
        if let Some(p) = pulse {
            ws.write_number(r, 2, *p as f64).unwrap();
        }
        if let Some(existing_rid) = rid {
            if let Ok(n) = existing_rid.parse::<i64>() {
                ws.write_number(r, 3, n as f64).unwrap();
            } else {
                ws.write_string(r, 3, *existing_rid).unwrap();
            }
        }
    }

    let guide = wb.add_worksheet();
    guide.set_name("Hướng dẫn").unwrap();
    guide.write_string(0, 0, "Keep me").unwrap();

    wb.save(path).unwrap();
}

fn write_validation_xlsx(path: &Path) {
    let module = HealthCheckupModule;
    let mapping = HsskMappingService::new(AppSettings::default())
        .with_workspace_config_dir(None)
        .load_for_mode(&module, BatchMode::Create, None)
        .unwrap();

    let mut headers: Vec<String> = mapping.columns.keys().cloned().collect();
    headers.push("ExtraIgnoredColumn".to_string());

    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(0, c as u16, h).unwrap();
    }

    let write_row = |ws: &mut rust_xlsxwriter::Worksheet, r: u32, is_valid: bool| {
        for (c, h) in headers.iter().enumerate() {
            let col = c as u16;
            match h.as_str() {
                "Họ và tên*" => {
                    ws.write_string(
                        r,
                        col,
                        if is_valid {
                            "Nguyễn Văn An"
                        } else {
                            "Trần Thị Bình"
                        },
                    )
                    .unwrap();
                }
                "Số CCCD/Mã định danh công dân*" => {
                    if is_valid {
                        ws.write_string(r, col, "079099000123").unwrap();
                    }
                }
                "Ngày khám*" => {
                    ws.write_string(r, col, if is_valid { "17/06/2026" } else { "18/06/2026" })
                        .unwrap();
                }
                "Mạch (lần/phút)" if is_valid => {
                    ws.write_number(r, col, 250.0).unwrap();
                }
                "Cân nặng (kg)*" if is_valid => {
                    ws.write_number(r, col, 55.0).unwrap();
                }
                "Chiều cao (cm)*" if is_valid => {
                    ws.write_number(r, col, 165.0).unwrap();
                }
                "Phân loại sức khỏe*" => {
                    ws.write_string(r, col, "1").unwrap();
                }
                "Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)" => {
                    ws.write_string(r, col, "Z00.0").unwrap();
                }
                "Ngày kết luận*" => {
                    ws.write_string(r, col, if is_valid { "17/06/2026" } else { "18/06/2026" })
                        .unwrap();
                }
                "Bác sĩ kết luận*" => {
                    ws.write_string(r, col, "BS. Nguyễn Thị Hoa").unwrap();
                }
                "ExtraIgnoredColumn" if is_valid => {
                    ws.write_string(r, col, "ignored").unwrap();
                }
                _ => {}
            }
        }
    };

    // Row 2: valid, pulse=250 (triggers range warning)
    write_row(ws, 1, true);
    // Row 3: invalid (missing required Số CCCD/Mã định danh công dân*)
    write_row(ws, 2, false);

    wb.save(path).unwrap();
}

#[test]
fn hssk_tool_descriptor_workflows_and_zero_network_auth_lifecycle() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().unwrap());
    let secrets: Arc<dyn nexa_platform::secrets::SecretStore> =
        Arc::new(InMemorySecretStore::new());
    let ctx = ToolContext {
        settings: settings.clone(),
        store,
        secrets: secrets.clone(),
    };

    let tool = HsskTool::new();
    let desc = tool.descriptor();
    assert_eq!(desc.id, HSSK_TOOL_ID);
    assert_eq!(desc.cli_command, "hssk");
    assert_eq!(desc.category, ToolCategory::PortalIntegrations);
    assert_eq!(desc.icon, ToolIcon::Stethoscope);
    assert_eq!(
        desc.auth,
        AuthRequirement::Provider {
            provider_id: "hssk",
            provider_name: "HSSK (hososuckhoe.com.vn)",
            supports_offline_work: true,
        }
    );
    assert!(desc.capabilities.runs_offline);
    assert!(desc.capabilities.uses_network);
    assert!(desc.capabilities.supports_batch_jobs);
    assert!(desc.capabilities.records_run_history);
    assert!(desc.capabilities.has_cli);
    assert!(desc.capabilities.has_gui);

    let workflows = tool.workflows(Language::Vi);
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].id, "health-checkup");
    assert!(!tool.user_guide(Language::Vi).is_empty());
    assert!(
        !tool
            .workflow_guide("health-checkup", Language::En)
            .is_empty()
    );

    // 1. SignedOut initially
    assert_eq!(tool.auth_status(&ctx), ToolAuthStatus::SignedOut);

    // 2. Valid JWT + cached profile -> Authenticated with masked identity
    let vault = hssk_vault(&settings, secrets.clone());
    let future_jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1IiwiZXhwIjo0MTAyNDQ0ODAwfQ.sigfuture";
    vault
        .save_json_secret(
            HSSK_TOKEN_SECRET_KEY,
            &TokenData::from_token(future_jwt, None),
        )
        .unwrap();
    vault
        .save_metadata(
            HSSK_PROFILE_METADATA_KEY,
            &ProfileData {
                display_name: "Trạm Y tế A".into(),
                username: "yt_27084_admin".into(),
                healthfacilities_id: Some("27084".into()),
                ..Default::default()
            },
        )
        .unwrap();

    match tool.auth_status(&ctx) {
        ToolAuthStatus::Authenticated {
            identity,
            organization,
            expires_in_secs,
        } => {
            assert_eq!(identity.as_deref(), Some("yt_270…dmin"));
            assert_eq!(organization.as_deref(), Some("Trạm Y tế A (27084)"));
            assert!(expires_in_secs.unwrap_or(0) > 0);
        }
        other => panic!("expected Authenticated, got {other:?}"),
    }

    // 3. Expired JWT -> Expired with masked identity
    let expired_jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1IiwiZXhwIjoxMDAwMDAwfQ.sigold";
    vault
        .save_json_secret(
            HSSK_TOKEN_SECRET_KEY,
            &TokenData::from_token(expired_jwt, None),
        )
        .unwrap();
    assert_eq!(
        tool.auth_status(&ctx),
        ToolAuthStatus::Expired {
            identity: Some("yt_270…dmin".to_string())
        }
    );

    // 4. clear_session -> SignedOut + profile removed
    tool.clear_session(&ctx).unwrap();
    assert_eq!(tool.auth_status(&ctx), ToolAuthStatus::SignedOut);
    assert!(
        vault
            .load_metadata::<ProfileData>(HSSK_PROFILE_METADATA_KEY)
            .is_none()
    );

    // 5. HsskToolRuntime wires all services cleanly
    let runtime = HsskToolRuntime::new(ctx, HsskConfig::default());
    assert_eq!(runtime.registry().len(), 1);
    assert_eq!(runtime.config().token_exp_skew, 120);
    assert!(
        !runtime
            .session_service()
            .restore_session()
            .has_valid_token(60)
    );
    assert!(
        runtime
            .export_preset_service()
            .list("health-checkup")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn module_registry_lookup_and_builtin_health_checkup() {
    assert_eq!(DEFAULT_MODULE_ID, "health-checkup");
    let reg = ModuleRegistry::with_builtin_modules();
    assert!(!reg.is_empty());
    assert_eq!(reg.len(), 1);

    let default = reg.default_module();
    assert_eq!(default.id(), DEFAULT_MODULE_ID);
    assert_eq!(default.id(), "health-checkup");
    assert_eq!(default.display_name(Language::Vi), "Kết quả khám sức khỏe");
    assert_eq!(default.display_name(Language::En), "Health Checkup Results");

    let caps = default.capabilities();
    assert!(caps.supports_create);
    assert!(!caps.supports_update);
    assert!(caps.supports_delete);
    assert!(caps.supports_autofill);
    assert!(!caps.supports_export);

    let by_get = reg.get("health-checkup").expect("builtin module");
    assert_eq!(by_get.id(), "health-checkup");
    assert!(reg.get("nonexistent-module").is_none());

    let list = reg.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id(), "health-checkup");

    let err = reg.resolve("unknown-mod").err().unwrap();
    assert_eq!(
        err,
        MappingResolveError::UnknownModule {
            module_id: "unknown-mod".to_string()
        }
    );
}

#[test]
fn mapping_profile_service_fallback_order_errors_and_defaults() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let ws_cfg = dir.path().join("workspace_config_hssk");
    fs::create_dir_all(&ws_cfg).unwrap();

    let module = HealthCheckupModule;

    // 1. Neither tool_workflow_config_dir nor workspace config has files -> ModuleDefault
    let svc_no_ws = HsskMappingService::new(settings.clone()).with_workspace_config_dir(None);
    let resolved_default = svc_no_ws
        .resolve_base_mapping(&module, None)
        .expect("module default");
    assert_eq!(resolved_default.source, MappingSource::ModuleDefault);

    // Active mapping path lives under <config_dir>/tools/hssk/health-checkup/mapping.yaml
    let expected_mod_path = settings
        .tool_workflow_config_dir("hssk", "health-checkup")
        .unwrap()
        .join("mapping.yaml");
    assert_eq!(
        svc_no_ws.active_mapping_path(module.id()).unwrap(),
        expected_mod_path
    );

    // Critical guard: root workspace_config/mapping.yaml is NEVER loaded for health-checkup
    let svc =
        HsskMappingService::new(settings.clone()).with_workspace_config_dir(Some(ws_cfg.clone()));
    let root_ws_yaml = module.default_mapping_yaml().replace(
        "reasonsMedicalexamination: \"\"",
        "reasonsMedicalexamination: \"ROOT_IGNORED\"",
    );
    fs::write(ws_cfg.join("mapping.yaml"), &root_ws_yaml).unwrap();
    let resolved_root_ignored = svc.resolve_base_mapping(&module, None).unwrap();
    assert_eq!(resolved_root_ignored.source, MappingSource::ModuleDefault);

    // 2. Per-module workspace config (ws_cfg/health-checkup/mapping.yaml) wins over ModuleDefault
    let hc_ws_dir = ws_cfg.join("health-checkup");
    fs::create_dir_all(&hc_ws_dir).unwrap();
    let ws_mapping_path = hc_ws_dir.join("mapping.yaml");
    let ws_yaml = module.default_mapping_yaml().replace(
        "reasonsMedicalexamination: \"\"",
        "reasonsMedicalexamination: \"WS_REASON\"",
    );
    fs::write(&ws_mapping_path, &ws_yaml).unwrap();

    let resolved_ws = svc.resolve_base_mapping(&module, None).unwrap();
    assert_eq!(
        resolved_ws.source,
        MappingSource::WorkspaceConfig(ws_mapping_path.clone())
    );
    assert_eq!(
        resolved_ws
            .config
            .defaults
            .medical_record_info
            .get("reasonsMedicalexamination"),
        Some(&json!("WS_REASON"))
    );

    // 3. Per-workflow tool_workflow_config_dir wins over workspace config
    let mod_mapping_path = svc.active_mapping_path(module.id()).unwrap();
    fs::create_dir_all(mod_mapping_path.parent().unwrap()).unwrap();
    let mod_yaml = module.default_mapping_yaml().replace(
        "reasonsMedicalexamination: \"\"",
        "reasonsMedicalexamination: \"MOD_REASON\"",
    );
    fs::write(&mod_mapping_path, &mod_yaml).unwrap();

    let resolved_mod = svc.resolve_base_mapping(&module, None).unwrap();
    assert_eq!(
        resolved_mod.source,
        MappingSource::ModuleConfig(mod_mapping_path.clone())
    );
    assert_eq!(
        resolved_mod
            .config
            .defaults
            .medical_record_info
            .get("reasonsMedicalexamination"),
        Some(&json!("MOD_REASON"))
    );

    // 4. Explicit override path: missing -> MappingResolveError::NotFound
    let missing_path = dir.path().join("does_not_exist.yaml");
    let not_found_err = svc
        .resolve_base_mapping(&module, Some(&missing_path))
        .unwrap_err();
    assert!(matches!(
        not_found_err,
        MappingResolveError::NotFound { .. }
    ));

    // 5. Broken module YAML returns MappingResolveError::Invalid (does NOT silently fall back)
    fs::write(
        &mod_mapping_path,
        "identifier:\n  column: MissingCol\ncolumns: {}\n",
    )
    .unwrap();
    let invalid_err = svc.resolve_base_mapping(&module, None).unwrap_err();
    assert!(matches!(invalid_err, MappingResolveError::Invalid { .. }));

    // 6. Save & read record defaults in tool_workflow_config_dir
    fs::remove_file(&mod_mapping_path).unwrap();
    let mut rec_info = Map::new();
    rec_info.insert("healthfacilitiesId".to_string(), json!("27084"));
    let saved_path = svc.save_record_defaults(&module, &rec_info).unwrap();
    assert_eq!(saved_path, mod_mapping_path);
    assert_eq!(
        svc.extract_default_facility(&module, None).as_deref(),
        Some("27084")
    );

    // 7. Delete overlay resolution
    let del_cfg = svc.load_for_mode(&module, BatchMode::Delete, None).unwrap();
    assert_eq!(del_cfg.columns.len(), 2);
    assert!(
        del_cfg
            .columns
            .values()
            .any(|c| c.target == "medicalRecordId")
    );
}

#[test]
fn autofill_service_matches_sqlite_namespace_preserves_existing_and_never_mutates_input() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    assert_eq!(ledger_namespace(HSSK_TOOL_ID, module.id()), HC_LEDGER_NS);

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    // Row 2 key: 2700020596A|17/06/2026 -> 9001 under "hssk:health-checkup"
    store
        .mark_done(
            HC_LEDGER_NS,
            "2700020596A|17/06/2026",
            Some("101"),
            Some("9001"),
            100.0,
        )
        .unwrap();
    // Row 3 key: 2700020597B|17/06/2026 -> 9002 (but row 3 already has 77777 in Excel -> must NOT overwrite)
    store
        .mark_done(
            HC_LEDGER_NS,
            "2700020597B|17/06/2026",
            Some("102"),
            Some("9002"),
            101.0,
        )
        .unwrap();
    // Bare "health-checkup" (legacy/unnamespaced) must stay isolated and NOT match!
    store
        .mark_done(
            "health-checkup",
            "2700020598C|18/06/2026",
            Some("103"),
            Some("9999"),
            102.0,
        )
        .unwrap();
    // Pending entry must NOT match
    store
        .mark_pending(HC_LEDGER_NS, "2700020599D|19/06/2026", 103.0)
        .unwrap();

    let input_path = dir.path().join("patients_update.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[
            ("2700020596A", "17/06/2026", Some(78), None), // blank -> matched 9001
            ("2700020597B", "17/06/2026", Some(82), Some("77777")), // already filled -> preserved
            ("2700020598C", "18/06/2026", Some(70), None), // wrong namespace -> unmatched
            ("2700020599D", "19/06/2026", Some(72), None), // pending only -> unmatched
        ],
    );
    let original_bytes = fs::read(&input_path).unwrap();

    let autofill = HsskAutofillService::new(store, mapping_svc, HsskConfig::default());
    let summary = autofill
        .autofill_workbook(&module, &input_path, None, None)
        .unwrap();

    let expected_out = default_autofilled_output_path(&input_path);
    assert_eq!(summary.total_rows, 4);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.matched_offline, 1);
    assert_eq!(summary.matched_online, 0);
    assert_eq!(summary.already_filled, 1);
    assert_eq!(summary.unmatched, 2);
    assert_eq!(summary.output_path, expected_out);
    assert_eq!(
        expected_out.file_name().unwrap().to_str().unwrap(),
        "patients_update_autofilled.xlsx"
    );

    // Input workbook must be byte-for-byte untouched
    assert_eq!(fs::read(&input_path).unwrap(), original_bytes);

    // Verify enriched output workbook contents and preserved extra sheet
    let mut wb = open_workbook_auto(&summary.output_path).unwrap();
    assert_eq!(
        wb.sheet_names(),
        &["Dữ liệu".to_string(), "Hướng dẫn".to_string()]
    );
    let range = wb.worksheet_range("Dữ liệu").unwrap();
    let rows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0][3], Data::String("Mã hồ sơ".into()));
    assert_eq!(rows[1][3], Data::Float(9001.0)); // filled!
    assert_eq!(rows[2][3], Data::Float(77777.0)); // preserved!
    assert_eq!(rows[3][3], Data::Empty); // unmatched
    assert_eq!(rows[4][3], Data::Empty); // pending not filled

    // Input overwrite guard
    let err = autofill
        .autofill_workbook(&module, &input_path, Some(&input_path), None)
        .unwrap_err();
    assert!(matches!(err, NexaError::Config(_)));
}

#[test]
fn autofill_service_handles_three_row_update_template_and_round_trips_via_read_rows() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store
        .mark_done(
            HC_LEDGER_NS,
            "2700020596A|17/06/2026",
            Some("101"),
            Some("9001"),
            100.0,
        )
        .unwrap();
    store
        .mark_done(
            HC_LEDGER_NS,
            "2700020597B|17/06/2026",
            Some("102"),
            Some("9002"),
            101.0,
        )
        .unwrap();

    // Generate a real 3-row Update template via `make_template`
    let tpl_path = dir.path().join("update_tpl_blank.xlsx");
    make_template(
        module.schema(),
        &upd_mapping,
        TemplateMode::Update,
        &tpl_path,
        false,
        false,
    )
    .unwrap();

    // Copy Rows 1-3 (banners, headers, hints) + "Hướng dẫn" sheet and populate data on Rows 4-6
    let mut tpl_wb = open_workbook_auto(&tpl_path).unwrap();
    let tpl_range = tpl_wb.worksheet_range("Dữ liệu").unwrap();
    let tpl_rows: Vec<Vec<Data>> = tpl_range.rows().take(3).map(|r| r.to_vec()).collect();
    assert_eq!(tpl_rows.len(), 3);
    let headers: Vec<String> = tpl_rows[1].iter().map(|c| c.to_string()).collect();
    let id_col = headers
        .iter()
        .position(|h| h == "Số CCCD/Mã định danh công dân*")
        .unwrap() as u16;
    let rid_col = headers.iter().position(|h| h == "Mã hồ sơ").unwrap() as u16;
    let date_col = headers.iter().position(|h| h == "Ngày khám*").unwrap() as u16;
    let name_col = headers.iter().position(|h| h == "Họ và tên*").unwrap() as u16;

    let input_path = dir.path().join("update_three_row_input.xlsx");
    let mut in_wb = rust_xlsxwriter::Workbook::new();
    let ws = in_wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    for (r, row_cells) in tpl_rows.iter().enumerate() {
        for (c, cell) in row_cells.iter().enumerate() {
            let s = cell.to_string();
            if !s.is_empty() {
                ws.write_string(r as u32, c as u16, &s).unwrap();
            }
        }
    }
    // Row 4 (0-based 3): blank Mã hồ sơ -> matches DB "9001"
    ws.write_string(3, name_col, "Nguyễn Văn An").unwrap();
    ws.write_string(3, id_col, "2700020596A").unwrap();
    ws.write_string(3, date_col, "17/06/2026").unwrap();

    // Row 5 (0-based 4): already filled -> preserved "77777"
    ws.write_string(4, name_col, "Trần Thị Bình").unwrap();
    ws.write_string(4, id_col, "2700020597B").unwrap();
    ws.write_string(4, date_col, "17/06/2026").unwrap();
    ws.write_number(4, rid_col, 77777.0).unwrap();

    // Row 6 (0-based 5): blank Mã hồ sơ -> unmatched
    ws.write_string(5, name_col, "Lê Văn Cường").unwrap();
    ws.write_string(5, id_col, "2700020598C").unwrap();
    ws.write_string(5, date_col, "18/06/2026").unwrap();

    let guide_range = tpl_wb.worksheet_range("Hướng dẫn").unwrap();
    let guide_ws = in_wb.add_worksheet();
    guide_ws.set_name("Hướng dẫn").unwrap();
    for (r, row_cells) in guide_range.rows().enumerate() {
        for (c, cell) in row_cells.iter().enumerate() {
            let s = cell.to_string();
            if !s.is_empty() {
                guide_ws.write_string(r as u32, c as u16, &s).unwrap();
            }
        }
    }
    in_wb.save(&input_path).unwrap();

    let autofill = HsskAutofillService::new(store, mapping_svc, HsskConfig::default());
    let summary = autofill
        .autofill_workbook(&module, &input_path, None, None)
        .unwrap();

    // Row 3 hint row must NOT be counted or overwritten as a patient row
    assert_eq!(summary.total_rows, 3);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.already_filled, 1);
    assert_eq!(summary.unmatched, 1);

    // Inspect raw cells of the autofilled workbook
    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    assert_eq!(
        out_wb.sheet_names(),
        &["Dữ liệu".to_string(), "Hướng dẫn".to_string()]
    );
    let out_range = out_wb.worksheet_range("Dữ liệu").unwrap();
    let out_rows: Vec<Vec<Data>> = out_range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(out_rows.len(), 6);
    // Row 1 banners preserved
    let out_banners: Vec<String> = out_rows[0]
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        out_banners,
        vec![
            "THÔNG TIN HÀNH CHÍNH",
            "KHÁM THỂ LỰC",
            "KHÁM LÂM SÀNG",
            "KẾT LUẬN"
        ]
    );
    // Row 2 headers preserved
    assert_eq!(
        out_rows[1][rid_col as usize],
        Data::String("Mã hồ sơ".into())
    );
    // Row 3 hints intact and NOT overwritten
    assert_eq!(out_rows[2][rid_col as usize], tpl_rows[2][rid_col as usize]);
    assert_eq!(out_rows[2][id_col as usize], tpl_rows[2][id_col as usize]);
    // Data rows
    assert_eq!(out_rows[3][rid_col as usize], Data::Float(9001.0));
    assert_eq!(out_rows[4][rid_col as usize], Data::Float(77777.0));
    assert_eq!(out_rows[5][rid_col as usize], Data::Empty);

    // Round-trip back through `reader::read_rows`
    let mut warnings = Vec::new();
    let read_back = read_rows(
        &summary.output_path,
        &upd_mapping,
        Some(|m: Msg| warnings.push(m)),
    )
    .unwrap();
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(read_back.len(), 3);
    assert_eq!(read_back[0].row_index, 4);
    assert_eq!(
        read_back[0].cell_str("Số CCCD/Mã định danh công dân*"),
        Some("2700020596A")
    );
    assert_eq!(read_back[0].cell_str("Mã hồ sơ"), Some("9001"));
    assert_eq!(read_back[1].row_index, 5);
    assert_eq!(read_back[1].cell_str("Mã hồ sơ"), Some("77777"));
    assert_eq!(read_back[2].row_index, 6);
    assert_eq!(read_back[2].cell_str("Mã hồ sơ"), None);
}

#[test]
fn export_preset_service_crud_uses_hssk_namespace() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let presets = HsskExportPresetService::new(store.clone());

    let created = presets
        .save_fields(
            "p-1",
            "record-export",
            "Vitals Only",
            &["medicalIdentifierCode".into(), "pulse".into()],
        )
        .unwrap();
    assert_eq!(created.namespace, "hssk:record-export");
    assert_eq!(
        HsskExportPresetService::parse_fields(&created).unwrap(),
        vec!["medicalIdentifierCode", "pulse"]
    );
    assert_eq!(presets.list("record-export").unwrap().len(), 1);
    assert!(presets.get("record-export", "p-1").unwrap().is_some());

    // Invalid JSON rejected
    let mut bad = created.clone();
    bad.fields_json = "{not-an-array}".to_string();
    assert!(matches!(presets.save(&bad), Err(StorageError::Json(_))));

    presets.delete("p-1").unwrap();
    assert!(presets.list("record-export").unwrap().is_empty());
}

#[test]
fn validation_service_reports_counts_errors_and_warnings() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;

    let xlsx = dir.path().join("validate.xlsx");
    write_validation_xlsx(&xlsx);

    let report = HsskValidationService::validate_with_profile(
        &mapping_svc,
        &module,
        BatchMode::Create,
        &xlsx,
        None,
    )
    .unwrap();

    assert_eq!(report.module_id, "health-checkup");
    assert_eq!(report.total_rows, 2);
    assert_eq!(report.valid_rows, 1);
    assert_eq!(report.invalid_rows, 1);
    assert!(!report.is_ok());
    assert_eq!(report.error_count, 1);
    assert_eq!(report.warning_count, 1);
    assert_eq!(report.rows_with_warnings, 1);
    assert_eq!(report.header_warnings.len(), 1);
    assert_eq!(
        report.header_warnings[0].code,
        MessageCode::LogUnmappedColumns
    );
}

#[tokio::test]
async fn session_service_two_step_login_restore_facility_check_and_logout() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": "0976xxx456",
            "message": "OTP sent"
        })))
        .mount(&server)
        .await;

    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1IiwiZXhwIjo0MTAyNDQ0ODAwfQ.sig123";
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": {
                "access_token": jwt,
                "token_type": "Bearer",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Trạm Y tế Test",
                "username": "yt_27084_admin"
            }
        })))
        .mount(&server)
        .await;

    let secret_store = Arc::new(InMemorySecretStore::new());
    let session_svc = HsskSessionService::with_secret_store(settings, config, secret_store);

    // Initially empty & not facility-ready for Create
    assert!(!session_svc.restore_session().has_valid_token(60));
    assert_eq!(
        session_svc.check_live_facility_readiness(BatchMode::Create, None),
        FacilityReadiness::Missing
    );
    assert_eq!(
        session_svc.check_live_facility_readiness(BatchMode::Update, None),
        FacilityReadiness::NotRequired
    );

    let creds = Credentials::new("yt_27084_admin", "pass123");
    let challenge = session_svc.initiate_signin(&creds).await.unwrap();
    assert_eq!(challenge.masked_phone, "0976xxx456");

    let otp = OtpCode::new("012345");
    let auth_session = session_svc
        .verify_otp_and_commit(&creds, &otp)
        .await
        .unwrap();
    assert_eq!(auth_session.token.token, jwt);
    match auth_session.profile {
        ProfileOutcome::Loaded(p) => {
            assert_eq!(p.healthfacilities_id.as_deref(), Some("27084"));
        }
        other => panic!("expected loaded profile, got {other:?}"),
    }

    let restored = session_svc.restore_session();
    assert!(restored.has_valid_token(60));
    assert_eq!(
        session_svc.check_live_facility_readiness(BatchMode::Create, None),
        FacilityReadiness::Ready {
            facility_id: "27084".to_string(),
            source: FacilitySource::Profile,
        }
    );

    session_svc.logout().unwrap();
    let after_logout = session_svc.restore_session();
    assert!(!after_logout.has_valid_token(60));
    assert!(after_logout.profile.is_none());
}

struct CreateOnlyStubModule;

impl ClinicalModule for CreateOnlyStubModule {
    fn id(&self) -> &'static str {
        "create-only-stub"
    }

    fn nav_group(&self) -> NavGroup {
        NavGroup::ClinicalWorkflow
    }

    fn display_name(&self, _lang: Language) -> &'static str {
        "Create Only Stub"
    }

    fn description(&self, _lang: Language) -> &'static str {
        "Create-only test stub"
    }

    fn capabilities(&self) -> ModuleCapabilities {
        ModuleCapabilities {
            supports_create: true,
            supports_update: false,
            supports_delete: false,
            supports_export: false,
            supports_autofill: false,
        }
    }

    fn schema(&self) -> &dyn RecordSchema {
        HealthCheckupModule.schema()
    }

    fn default_mapping_yaml(&self) -> &'static str {
        HealthCheckupModule.default_mapping_yaml()
    }

    fn default_update_overlay_yaml(&self) -> &'static str {
        HealthCheckupModule.default_update_overlay_yaml()
    }

    fn make_batch_op(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
    ) -> Result<Box<dyn BatchOperation>, NexaError> {
        HealthCheckupModule.make_batch_op(mode, mapping)
    }
}

#[tokio::test]
async fn batch_service_rejects_unsupported_update_and_delete_for_create_only_module() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = HsskConfig::default();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    let mut registry = ModuleRegistry::new();
    registry.register(Arc::new(CreateOnlyStubModule));

    let service = HsskBatchService::with_store(settings.clone(), config.clone(), registry, store)
        .with_mapping_service(HsskMappingService::new(settings).with_workspace_config_dir(None));

    // Create template succeeds
    let create_tpl = dir.path().join("create_stub.xlsx");
    service
        .generate_template(
            "create-only-stub",
            TemplateMode::Create,
            &create_tpl,
            None,
            false,
            false,
        )
        .unwrap();
    assert!(create_tpl.is_file());

    // Update & Delete templates fail with NexaError::Config
    for mode in [TemplateMode::Update, TemplateMode::Delete] {
        let out = dir.path().join(format!("unsupported_{mode:?}.xlsx"));
        let err = service
            .generate_template("create-only-stub", mode, &out, None, false, false)
            .unwrap_err();
        assert!(
            matches!(err, NexaError::Config(ref msg) if msg.contains("create-only-stub")),
            "expected NexaError::Config for {mode:?}, got {err:?}"
        );
    }

    // Update & Delete batch runs fail with NexaError::Config
    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    for batch_mode in [BatchMode::Update, BatchMode::Delete] {
        let req = BatchRunRequest {
            module_id: "create-only-stub".to_string(),
            batch_mode,
            input_path: create_tpl.clone(),
            explicit_mapping: None,
            execution_mode: ExecutionMode::DryRun,
            limit: None,
            delay_override: None,
            retry_pending: false,
            reset_ledger: false,
            token: None,
            token_exp_unix: None,
            profile: None,
            cancel: CancellationToken::new(),
        };
        let err = service
            .run_batch_with_transport(req, &mut client, Callbacks::default())
            .await
            .unwrap_err();
        assert!(
            matches!(err, NexaError::Config(ref msg) if msg.contains("create-only-stub")),
            "expected NexaError::Config for {batch_mode:?}, got {err:?}"
        );
    }
}

#[tokio::test]
async fn builtin_health_checkup_module_supports_create_delete_autofill_and_rejects_update() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = HsskConfig::default();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let reg = ModuleRegistry::with_builtin_modules();

    let hc = reg
        .get("health-checkup")
        .expect("health-checkup registered in builtin modules");
    assert_eq!(hc.id(), "health-checkup");
    assert_eq!(hc.nav_group(), NavGroup::ClinicalWorkflow);
    assert_eq!(hc.display_name(Language::Vi), "Kết quả khám sức khỏe");
    assert_eq!(hc.display_name(Language::En), "Health Checkup Results");

    let caps = hc.capabilities();
    assert!(caps.supports_create);
    assert!(!caps.supports_update);
    assert!(caps.supports_delete);
    assert!(!caps.supports_export);
    assert!(caps.supports_autofill);

    let service = HsskBatchService::with_store(settings.clone(), config.clone(), reg, store)
        .with_mapping_service(HsskMappingService::new(settings).with_workspace_config_dir(None));

    let create_tpl = dir.path().join("health_checkup_create.xlsx");
    service
        .generate_template(
            "health-checkup",
            TemplateMode::Create,
            &create_tpl,
            None,
            true,
            false,
        )
        .unwrap();
    assert!(create_tpl.is_file());

    let delete_tpl = dir.path().join("health_checkup_delete.xlsx");
    service
        .generate_template(
            "health-checkup",
            TemplateMode::Delete,
            &delete_tpl,
            None,
            false,
            false,
        )
        .unwrap();
    assert!(delete_tpl.is_file());

    let report = HsskValidationService::validate_with_profile(
        service.mapping_service(),
        &*hc,
        BatchMode::Create,
        &create_tpl,
        None,
    )
    .unwrap();
    assert!(
        report.is_ok(),
        "expected example template to validate cleanly: {:?}",
        report.error_rows().collect::<Vec<_>>()
    );
    assert_eq!(report.total_rows, 2);
    assert_eq!(report.warning_count, 0);

    let upd_out = dir.path().join("hc_unsupported_Update.xlsx");
    let err = service
        .generate_template(
            "health-checkup",
            TemplateMode::Update,
            &upd_out,
            None,
            false,
            false,
        )
        .unwrap_err();
    assert!(
        matches!(err, NexaError::Config(ref msg) if msg.contains("health-checkup")),
        "expected NexaError::Config for Update, got {err:?}"
    );

    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    let req = BatchRunRequest {
        module_id: "health-checkup".to_string(),
        batch_mode: BatchMode::Update,
        input_path: create_tpl.clone(),
        explicit_mapping: None,
        execution_mode: ExecutionMode::DryRun,
        limit: None,
        delay_override: None,
        retry_pending: false,
        reset_ledger: false,
        token: None,
        token_exp_unix: None,
        profile: None,
        cancel: CancellationToken::new(),
    };
    let err = service
        .run_batch_with_transport(req, &mut client, Callbacks::default())
        .await
        .unwrap_err();
    assert!(
        matches!(err, NexaError::Config(ref msg) if msg.contains("health-checkup")),
        "expected NexaError::Config for Update, got {err:?}"
    );
}

#[test]
fn autofill_service_offline_health_checkup_from_sqlite() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let reg = ModuleRegistry::with_builtin_modules();
    let hc = reg.get("health-checkup").unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store
        .mark_done(
            HC_LEDGER_NS,
            "079090001234|17/06/2026",
            Some("301"),
            Some("88001"),
            100.0,
        )
        .unwrap();

    let input_path = dir.path().join("hc_delete_input.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
        .unwrap();
    ws.write_string(0, 1, "Ngày khám*").unwrap();
    ws.write_string(0, 2, "Mã hồ sơ").unwrap();
    ws.write_string(0, 3, "Notes").unwrap();
    ws.write_string(0, 4, OFFICIAL_FACILITY_COLUMN_HEADER)
        .unwrap();
    ws.write_string(1, 3, "keep this note").unwrap();
    ws.write_string(1, 4, "FAC-1").unwrap();
    ws.write_number(2, 3, 42.0).unwrap();
    // Row 2: blank Mã hồ sơ -> matched offline 88001
    ws.write_string(1, 0, "079090001234").unwrap();
    ws.write_string(1, 1, "17/06/2026").unwrap();
    // Row 3: already filled -> preserved
    ws.write_string(2, 0, "079090005678").unwrap();
    ws.write_string(2, 1, "17/06/2026").unwrap();
    ws.write_number(2, 2, 77777.0).unwrap();
    // Row 4: unmatched
    ws.write_string(3, 0, "079090009999").unwrap();
    ws.write_string(3, 1, "18/06/2026").unwrap();
    wb.save(&input_path).unwrap();

    let autofill = HsskAutofillService::new(store, mapping_svc, HsskConfig::default());
    let summary = autofill
        .autofill_workbook(&*hc, &input_path, None, None)
        .unwrap();

    assert_eq!(summary.total_rows, 3);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.matched_offline, 1);
    assert_eq!(summary.matched_online, 0);
    assert_eq!(summary.already_filled, 1);
    assert_eq!(summary.unmatched, 1);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let range = out_wb.worksheet_range("Dữ liệu").unwrap();
    let rows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(rows[1][2], Data::Float(88001.0));
    assert_eq!(rows[2][2], Data::Float(77777.0));
    assert_eq!(rows[3][2], Data::Empty);
    assert_eq!(rows[1][3], Data::String("keep this note".into()));
    assert_eq!(rows[1][4], Data::String("FAC-1".into()));
    assert_eq!(rows[2][3], Data::Float(42.0));
}

#[tokio::test]
async fn autofill_with_mapping_online_resolves_dates_single_record_and_cancellation() {
    use wiremock::matchers::body_string_contains;

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());

    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store
        .mark_done(
            HC_LEDGER_NS,
            "2700020596A|17/06/2026",
            Some("101"),
            Some("9001"),
            100.0,
        )
        .unwrap();

    // Local hit 2700020596A must NOT trigger any network request.
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("2700020596A"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    // Row 3: 2700020597B -> patientId 202 -> epoch ms match (2026-06-16T17:00:00Z == 2026-06-17 +07:00)
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("2700020597B"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 202, "medicalIdentifierCode": "2700020597B"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":202"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [
                {"medicalRecordId": 5001, "examinationDate": 1781481600000_i64}, // 2026-06-15
                {"medicalRecordId": 5002, "examinationDate": 1781629200000_i64}  // 2026-06-16T17:00:00Z -> 2026-06-17 +07:00
            ]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    // Row 4: 2700020598C -> patientId 203 -> dd/MM/yyyy match
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("2700020598C"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 203, "medicalIdentifierCode": "2700020598C"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":203"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [
                {"medicalRecordId": "5003", "examinationDate": "18/06/2026 09:15:00"}
            ]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    // Row 5: 2700020599D -> patientId 204 -> multiple records on same date -> refused
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("2700020599D"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 204, "medicalIdentifierCode": "2700020599D"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":204"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [
                {"medicalRecordId": 5004, "examinationDate": "2026-06-19T08:00:00"},
                {"medicalRecordId": 5005, "examinationDate": "19/06/2026"}
            ]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    let input_path = dir.path().join("online_with_date.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[
            ("2700020596A", "17/06/2026", Some(78), None), // offline hit
            ("2700020597B", "17/06/2026", Some(78), None), // online epoch-ms hit -> 5002
            ("2700020598C", "18/06/2026", Some(78), None), // online dd/MM/yyyy hit -> 5003
            ("2700020599D", "19/06/2026", Some(78), None), // 2 records same date -> refused
        ],
    );

    let autofill = HsskAutofillService::new(store, mapping_svc, config.clone());
    let profile = ProfileData {
        username: "yt_27084_u".into(),
        healthfacilities_id: Some("27084".into()),
        ..Default::default()
    };
    let summary = autofill
        .autofill_workbook_online(
            &module,
            &input_path,
            Some(&dir.path().join("online_with_date_out.xlsx")),
            None,
            Some("test-token"),
            Some(&profile),
            Some(0.0),
            CancellationToken::new(),
        )
        .await
        .unwrap();

    assert_eq!(summary.total_rows, 4);
    assert_eq!(summary.matched, 3);
    assert_eq!(summary.matched_offline, 1);
    assert_eq!(summary.matched_online, 2);
    assert_eq!(summary.already_filled, 0);
    assert_eq!(summary.unmatched, 1);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let range = out_wb.worksheet_range("Dữ liệu").unwrap();
    let rows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(rows[1][3], Data::Float(9001.0));
    assert_eq!(rows[2][3], Data::Float(5002.0));
    assert_eq!(rows[3][3], Data::Float(5003.0));
    assert_eq!(rows[4][3], Data::Empty);

    // 2-column Delete sheet without examinationDate: fills ONLY if patient has exactly 1 record.
    server.reset().await;
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("2700020600E"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 301, "medicalIdentifierCode": "2700020600E"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":301"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"medicalRecordId": 6001, "examinationDate": "2026-06-20"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("2700020601F"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 302, "medicalIdentifierCode": "2700020601F"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":302"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [
                {"medicalRecordId": 6002, "examinationDate": "2026-06-20"},
                {"medicalRecordId": 6003, "examinationDate": "2026-06-21"}
            ]}
        })))
        .mount(&server)
        .await;

    let del_input = dir.path().join("delete_two_col.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Dữ liệu").unwrap();
        ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
            .unwrap();
        ws.write_string(0, 1, "Mã hồ sơ").unwrap();
        ws.write_string(1, 0, "2700020600E").unwrap();
        ws.write_string(2, 0, "2700020601F").unwrap();
        wb.save(&del_input).unwrap();
    }

    let mut client =
        HsskApiClient::new("test-token", config.clone(), CancellationToken::new(), None).unwrap();
    let del_summary = autofill
        .autofill_with_mapping_online(&module, &del_input, None, &upd_mapping, &mut client)
        .await
        .unwrap();
    assert_eq!(del_summary.total_rows, 2);
    assert_eq!(del_summary.matched, 1);
    assert_eq!(del_summary.matched_offline, 0);
    assert_eq!(del_summary.matched_online, 1);
    assert_eq!(del_summary.unmatched, 1);

    let mut del_out_wb = open_workbook_auto(&del_summary.output_path).unwrap();
    let del_rows: Vec<Vec<Data>> = del_out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(del_rows[1][1], Data::Float(6001.0));
    assert_eq!(del_rows[2][1], Data::Empty);

    // Cancelled token returns BatchCancelled without hitting the network.
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let mut cancelled_client = HsskApiClient::new("test-token", config, cancelled, None).unwrap();
    let cancel_err = autofill
        .autofill_with_mapping_online(
            &module,
            &del_input,
            Some(&dir.path().join("cancelled_out.xlsx")),
            &upd_mapping,
            &mut cancelled_client,
        )
        .await
        .unwrap_err();
    assert!(matches!(cancel_err, NexaError::BatchCancelled));
}

#[tokio::test]
async fn session_service_initiate_signin_outcome_and_resend_otp() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());

    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1IiwiZXhwIjo0MTAyNDQ0ODAwfQ.sig202";
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 202,
            "data": {
                "access_token": jwt,
                "token_type": "Bearer",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/send-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "OTP resent"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let session_svc = HsskSessionService::with_secret_store(
        settings,
        config,
        Arc::new(InMemorySecretStore::new()),
    );
    let creds = Credentials::new("yt_27084_admin", "pass123");

    let outcome = session_svc.initiate_signin_outcome(&creds).await.unwrap();
    match outcome {
        SigninOutcome::Authenticated(tok) => assert_eq!(tok.token, jwt),
        other => panic!("expected Authenticated, got {other:?}"),
    }

    session_svc.resend_otp(&creds).await.unwrap();
}

#[tokio::test]
async fn generate_template_async_syncs_caches_refreshes_and_falls_back_gracefully() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let service = HsskBatchService::with_store(
        settings.clone(),
        config.clone(),
        ModuleRegistry::with_builtin_modules(),
        store.clone(),
    )
    .with_mapping_service(
        HsskMappingService::new(settings.clone()).with_workspace_config_dir(None),
    );
    let hc = service.registry().default_module();
    let create_mapping = service
        .mapping_service()
        .load_for_template_mode(&*hc, TemplateMode::Create, None)
        .unwrap();
    let delete_mapping = service
        .mapping_service()
        .load_for_template_mode(&*hc, TemplateMode::Delete, None)
        .unwrap();

    // Delete mode does not sync catalogs -> NotApplicable
    let del_res = service
        .generate_template_async(
            "health-checkup",
            &dir.path().join("del.xlsx"),
            &delete_mapping,
            TemplateOptions {
                mode: TemplateMode::Delete,
                examples: false,
                protect: false,
                brand_label: Some("HSSK"),
            },
            TemplateCatalogOptions::default(),
            Some("tok"),
        )
        .await
        .unwrap();
    assert_eq!(del_res.catalog_status, CatalogSyncStatus::NotApplicable);

    // (a) Live sync writes SQLite catalog_cache under namespace "hssk" and returns SyncedLive
    Mock::given(method("GET"))
        .and(path(EXAM_OBJECT_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "codeVi": "888", "nameVi": "Khám sức khỏe trực tuyến" }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(PROVINCES_NEW_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "content": [{ "nameVi": "Tỉnh Live Mock", "code": "999" }] }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(JOBS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "content": [{ "code": "77", "nameVi": "Nghề Live Mock" }] }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let live_tpl = dir.path().join("live_create.xlsx");
    let live_res = service
        .generate_template_async(
            "health-checkup",
            &live_tpl,
            &create_mapping,
            TemplateOptions::default(),
            TemplateCatalogOptions::default(),
            Some("tok"),
        )
        .await
        .unwrap();
    assert!(live_tpl.is_file());
    assert!(matches!(
        live_res.catalog_status,
        CatalogSyncStatus::SyncedLive { .. }
    ));

    // Verify SQLite cache has exam_objects, provinces_new, jobs under "hssk" — NOT wards_new
    assert!(
        store
            .get_catalog(HSSK_TOOL_ID, CATALOG_KEY_EXAM_OBJECTS)
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .get_catalog(HSSK_TOOL_ID, CATALOG_KEY_PROVINCES_NEW)
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .get_catalog(HSSK_TOOL_ID, CATALOG_KEY_JOBS)
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .get_catalog(HSSK_TOOL_ID, CATALOG_KEY_WARDS_NEW)
            .unwrap()
            .is_none()
    );

    // Verify 4 clean sheets and embedded live catalog values in generated workbook
    let mut live_wb = open_workbook_auto(&live_tpl).unwrap();
    assert_eq!(
        live_wb.sheet_names(),
        &[
            "Dữ liệu",
            "DM Mã đối tượng KSK",
            "DM Địa chỉ",
            "DM Nghề nghiệp",
        ]
    );
    let exam_rows: Vec<Vec<Data>> = live_wb
        .worksheet_range("DM Mã đối tượng KSK")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(
        exam_rows[0]
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec!["TT", "Mã đối tượng", "Tên đối tượng KSK", "Ghi chú"]
    );
    assert!(exam_rows[1..].iter().any(|r| {
        r.iter()
            .any(|c| c.to_string().contains("Khám sức khỏe trực tuyến"))
    }));

    // (b) Second call within 24h returns CachedFresh with 0 HTTP requests
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let cached_tpl = dir.path().join("cached_create.xlsx");
    let cached_res = service
        .generate_template_async(
            "health-checkup",
            &cached_tpl,
            &create_mapping,
            TemplateOptions::default(),
            TemplateCatalogOptions::default(),
            Some("tok"),
        )
        .await
        .unwrap();
    assert!(cached_tpl.is_file());
    assert!(matches!(
        cached_res.catalog_status,
        CatalogSyncStatus::CachedFresh { .. }
    ));

    // (c) refresh_catalogs: true re-fetches from API
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(EXAM_OBJECT_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "codeVi": "889", "nameVi": "Khám refreshed" }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(PROVINCES_NEW_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "content": [{ "nameVi": "Tỉnh Refreshed", "code": "998" }] }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(JOBS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "content": [{ "code": "78", "nameVi": "Nghề Refreshed" }] }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let refreshed_tpl = dir.path().join("refreshed_create.xlsx");
    let refreshed_res = service
        .generate_template_async(
            "health-checkup",
            &refreshed_tpl,
            &create_mapping,
            TemplateOptions::default(),
            TemplateCatalogOptions {
                refresh_catalogs: true,
                offline: false,
            },
            Some("tok"),
        )
        .await
        .unwrap();
    assert!(refreshed_tpl.is_file());
    assert!(matches!(
        refreshed_res.catalog_status,
        CatalogSyncStatus::SyncedLive { .. }
    ));

    // (d1) offline: true succeeds with OfflineSeedFallback and 0 HTTP requests
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let offline_tpl = dir.path().join("offline_create.xlsx");
    let offline_res = service
        .generate_template_async(
            "health-checkup",
            &offline_tpl,
            &create_mapping,
            TemplateOptions::default(),
            TemplateCatalogOptions {
                refresh_catalogs: false,
                offline: true,
            },
            Some("tok"),
        )
        .await
        .unwrap();
    assert!(offline_tpl.is_file());
    assert_eq!(
        offline_res.catalog_status,
        CatalogSyncStatus::OfflineSeedFallback { reason: None }
    );

    // (d2) HTTP 500 error on fresh DB succeeds with OfflineSeedFallback + built-in 2025 seeds
    let fresh_store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let fresh_service = HsskBatchService::with_store(
        settings.clone(),
        config,
        ModuleRegistry::with_builtin_modules(),
        fresh_store,
    )
    .with_mapping_service(HsskMappingService::new(settings).with_workspace_config_dir(None));
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let err_fallback_tpl = dir.path().join("err_fallback_create.xlsx");
    let err_res = fresh_service
        .generate_template_async(
            "health-checkup",
            &err_fallback_tpl,
            &create_mapping,
            TemplateOptions::default(),
            TemplateCatalogOptions::default(),
            Some("tok"),
        )
        .await
        .unwrap();
    assert!(err_fallback_tpl.is_file());
    assert!(matches!(
        err_res.catalog_status,
        CatalogSyncStatus::OfflineSeedFallback { reason: Some(_) }
    ));
    let mut seed_wb = open_workbook_auto(&err_fallback_tpl).unwrap();
    let seed_prov_rows: Vec<Vec<Data>> = seed_wb
        .worksheet_range("DM Địa chỉ")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    // 1 header row + 3321 built-in 2025 ward rows
    assert_eq!(seed_prov_rows.len(), 3322);
}

#[tokio::test]
async fn exam_types_sync_caches_filters_group3_and_falls_back_gracefully() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let service = HsskBatchService::with_store(
        settings.clone(),
        config.clone(),
        ModuleRegistry::with_builtin_modules(),
        store.clone(),
    );

    // 1. Offline seed fallback when SQLite cache is empty
    let seed = service.load_cached_exam_types();
    assert_eq!(
        seed.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![100, 15, 16]
    );
    assert!(seed.iter().all(|e| e.group_type == Some(3)));

    // 2. Live sync fetches TYPE_EXAM_PATH, filters out non-groupType: 3, persists raw JSON under "hssk"
    Mock::given(method("GET"))
        .and(path(TYPE_EXAM_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": 100, "groupType": 3, "code": "KSK", "nameVi": "Khám sức khỏe" },
                { "id": 15, "groupType": 3, "nameVi": "Khám sức khỏe định kỳ" },
                { "id": 200, "groupType": 1, "nameVi": "Khám ngoại trú" },
                { "id": 300, "groupType": 3, "nameVi": "Deleted type", "isDelete": true }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut client =
        HsskApiClient::new("test-token", config.clone(), CancellationToken::new(), None).unwrap();
    let synced = service
        .sync_exam_types_with_transport(Some(&mut client), false)
        .await;
    assert_eq!(
        synced.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![100, 15]
    );
    assert!(
        store
            .get_catalog(HSSK_TOOL_ID, CATALOG_KEY_EXAM_TYPES)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        service
            .load_cached_exam_types()
            .iter()
            .map(|e| e.id)
            .collect::<Vec<_>>(),
        vec![100, 15]
    );

    // 3. Subsequent call within 24h hits cache without hitting server
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let cached_hit = service
        .sync_exam_types_with_transport(Some(&mut client), false)
        .await;
    assert_eq!(cached_hit, synced);

    // 4. force_refresh on server error gracefully falls back to cached items
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(TYPE_EXAM_PATH))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let err_fallback = service
        .sync_exam_types_with_transport(Some(&mut client), true)
        .await;
    assert_eq!(err_fallback, synced);

    // 5. Offline (None transport) on fresh store returns built-in seed
    let fresh_store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let fresh_service = HsskBatchService::with_store(
        settings,
        config,
        ModuleRegistry::with_builtin_modules(),
        fresh_store,
    );
    let offline = fresh_service
        .sync_exam_types_with_transport(None, false)
        .await;
    assert_eq!(offline, seed);
}

fn write_health_checkup_facility_workbook(path: &Path, facility_cells: &[Option<&str>]) {
    let module = HealthCheckupModule;
    let mapping = HsskMappingService::new(AppSettings::default())
        .with_workspace_config_dir(None)
        .load_for_mode(&module, BatchMode::Create, None)
        .unwrap();

    let mut headers: Vec<String> = mapping.columns.keys().cloned().collect();
    headers.push(OFFICIAL_FACILITY_COLUMN_HEADER.to_string());

    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    for (col_idx, hdr) in headers.iter().enumerate() {
        ws.write_string(0, col_idx as u16, hdr).unwrap();
    }

    for (idx, facility_opt) in facility_cells.iter().enumerate() {
        let r = (idx + 1) as u32;
        for (col_idx, hdr) in headers.iter().enumerate() {
            let val = match hdr.as_str() {
                "Họ và tên*" => Some("Nguyễn Văn An"),
                "Ngày tháng năm sinh*" => Some("01/01/1990"),
                "Giới tính*" => Some("Nam"),
                "Số CCCD/Mã định danh công dân*" => Some("079099000123"),
                "Tỉnh/Thành phố nơi ở hiện tại*" => Some("Thành phố Hà Nội"),
                "Xã/Phường nơi ở hiện tại*" => Some("Phường Ba Đình"),
                "Đối tượng Khám sức khỏe*" => {
                    Some("KSK: Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc")
                }
                "Cân nặng (kg)*" => Some("65"),
                "Chiều cao (cm)*" => Some("170"),
                "Phân loại thể lực*" => Some("1"),
                "Ngày khám*" => Some("17/06/2026"),
                "Phân loại sức khỏe*" => Some("1"),
                "Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)" => Some("Z00.0"),
                "Ngày kết luận*" => Some("17/06/2026"),
                "Bác sĩ kết luận*" => Some("BS. Nguyễn Thị Hoa"),
                h if h == OFFICIAL_FACILITY_COLUMN_HEADER => *facility_opt,
                _ => None,
            };
            if let Some(text) = val {
                ws.write_string(r, col_idx as u16, text).unwrap();
            }
        }
    }
    wb.save(path).unwrap();
}

#[test]
fn validation_service_enforces_facility_mismatch_guard_in_create_mode() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let profile_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;

    let xlsx = dir.path().join("checkup_fac.xlsx");
    write_health_checkup_facility_workbook(&xlsx, &[None, Some("27084"), Some("99999")]);

    // Create mode with account CSYT = "27084": blank + matching pass, mismatched fails
    let report = HsskValidationService::validate_with_profile_for_facility(
        &profile_svc,
        &module,
        BatchMode::Create,
        &xlsx,
        None,
        Some("27084"),
    )
    .unwrap();
    assert_eq!(report.total_rows, 3);
    assert_eq!(report.valid_rows, 2);
    assert_eq!(report.invalid_rows, 1);
    assert_eq!(report.rows[2].row_index, 4);
    assert_eq!(
        report.rows[2].errors[0].code,
        MessageCode::RowFacilityMismatch
    );
    assert_eq!(report.rows[2].errors[0].str_param("excel"), "99999");
    assert_eq!(report.rows[2].errors[0].str_param("account"), "27084");

    // Offline without signed-in account facility -> guard is skipped
    let offline_report = HsskValidationService::validate_with_profile_for_facility(
        &profile_svc,
        &module,
        BatchMode::Create,
        &xlsx,
        None,
        None,
    )
    .unwrap();
    assert!(offline_report.is_ok());
    assert_eq!(offline_report.valid_rows, 3);

    // Delete mode with "99999" in Column DC -> Delete skips Create facility guard
    let del_xlsx = dir.path().join("del_fac.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
        .unwrap();
    ws.write_string(0, 1, "Mã hồ sơ").unwrap();
    ws.write_string(0, 2, OFFICIAL_FACILITY_COLUMN_HEADER)
        .unwrap();
    ws.write_string(1, 0, "079099000123").unwrap();
    ws.write_string(1, 1, "55501").unwrap();
    ws.write_string(1, 2, "99999").unwrap();
    wb.save(&del_xlsx).unwrap();

    let del_report = HsskValidationService::validate_with_profile_for_facility(
        &profile_svc,
        &module,
        BatchMode::Delete,
        &del_xlsx,
        None,
        Some("27084"),
    )
    .unwrap();
    assert!(del_report.is_ok());
    assert_eq!(del_report.valid_rows, 1);
}

#[test]
fn autofill_service_offline_health_checkup_two_col_delete_template_prefix_match() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let hc = HealthCheckupModule;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    // Unique visit for 079090001111
    store
        .mark_done(
            HC_LEDGER_NS,
            "079090001111|17/06/2026",
            Some("401"),
            Some("88101"),
            100.0,
        )
        .unwrap();
    // Multi-visit for 079090002222 (ambiguous without date)
    store
        .mark_done(
            HC_LEDGER_NS,
            "079090002222|17/06/2026",
            Some("402"),
            Some("88201"),
            101.0,
        )
        .unwrap();
    store
        .mark_done(
            HC_LEDGER_NS,
            "079090002222|20/06/2026",
            Some("402"),
            Some("88202"),
            102.0,
        )
        .unwrap();

    // 2-column Delete template (no examinationDate column)
    let del_input = dir.path().join("hc_two_col_delete.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Dữ liệu").unwrap();
        ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
            .unwrap();
        ws.write_string(0, 1, "Mã hồ sơ").unwrap();
        ws.write_string(1, 0, "079090001111").unwrap(); // unique -> 88101
        ws.write_string(2, 0, "079090002222").unwrap(); // ambiguous -> unmatched
        ws.write_string(3, 0, "0790900011110").unwrap(); // longer id -> must not match prefix
        wb.save(&del_input).unwrap();
    }

    let autofill = HsskAutofillService::new(store, mapping_svc, HsskConfig::default());
    let summary = autofill
        .autofill_workbook(&hc, &del_input, None, None)
        .unwrap();

    assert_eq!(summary.total_rows, 3);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.matched_offline, 1);
    assert_eq!(summary.unmatched, 2);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let rows: Vec<Vec<Data>> = out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(rows[1][1], Data::Float(88101.0));
    assert_eq!(rows[2][1], Data::Empty);
    assert_eq!(rows[3][1], Data::Empty);

    // 3-column sheet where examinationDate exists: blank date row uses unique prefix fallback,
    // while explicit date row resolves multi-visit patient exactly.
    let mixed_input = dir.path().join("hc_mixed_blank_date.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Dữ liệu").unwrap();
        ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
            .unwrap();
        ws.write_string(0, 1, "Ngày khám*").unwrap();
        ws.write_string(0, 2, "Mã hồ sơ").unwrap();
        ws.write_string(1, 0, "079090001111").unwrap(); // blank date -> unique prefix 88101
        ws.write_string(2, 0, "079090002222").unwrap(); // blank date + multi-visit -> unmatched
        ws.write_string(3, 0, "079090002222").unwrap();
        ws.write_string(3, 1, "20/06/2026").unwrap(); // explicit date -> exact 88202
        wb.save(&mixed_input).unwrap();
    }

    let mixed_summary = autofill
        .autofill_workbook(&hc, &mixed_input, None, None)
        .unwrap();
    assert_eq!(mixed_summary.total_rows, 3);
    assert_eq!(mixed_summary.matched, 2);
    assert_eq!(mixed_summary.matched_offline, 2);
    assert_eq!(mixed_summary.unmatched, 1);

    let mut mixed_wb = open_workbook_auto(&mixed_summary.output_path).unwrap();
    let mixed_rows: Vec<Vec<Data>> = mixed_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(mixed_rows[1][2], Data::Float(88101.0));
    assert_eq!(mixed_rows[2][2], Data::Empty);
    assert_eq!(mixed_rows[3][2], Data::Float(88202.0));
}

#[tokio::test]
async fn autofill_with_mapping_online_matches_dash_dmy_and_nfd_spaced_headers() {
    use wiremock::matchers::body_string_contains;

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());

    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    // Row 2 hits SQLite offline even with NFD/spaced Excel headers
    store
        .mark_done(
            HC_LEDGER_NS,
            "079090001001|15/06/2026",
            Some("501"),
            Some("71001"),
            100.0,
        )
        .unwrap();

    // Row 3 hits online portal returning dd-MM-yyyy date ("17-06-2026")
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090001002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 502, "citizenIdentification": "079090001002"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":502"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [
                {"medicalRecordId": 72001, "examinationDate": "16-06-2026"},
                {"medicalRecordId": 72002, "examinationDate": "17-06-2026"}
            ]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    let input_path = dir.path().join("nfd_spaced_dash_dmy.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Dữ liệu").unwrap();
        // NFD combining marks, extra spaces, and NBSP in headers
        ws.write_string(
            0,
            0,
            "  So\u{0302}\u{0301}  CCCD/Ma\u{0303}\u{00A0}đi\u{0323}nh danh công dân* ",
        )
        .unwrap();
        ws.write_string(0, 1, "Nga\u{0300}y   khám*").unwrap();
        ws.write_string(0, 2, "Ma\u{0303}\u{00A0}  hồ   sơ")
            .unwrap();

        ws.write_string(1, 0, "079090001001").unwrap();
        ws.write_string(1, 1, "15/06/2026").unwrap();

        ws.write_string(2, 0, "079090001002").unwrap();
        ws.write_string(2, 1, "17/06/2026").unwrap();
        wb.save(&input_path).unwrap();
    }

    let autofill = HsskAutofillService::new(store, mapping_svc, config.clone());
    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    let summary = autofill
        .autofill_with_mapping_online(&module, &input_path, None, &upd_mapping, &mut client)
        .await
        .unwrap();

    assert_eq!(summary.total_rows, 2);
    assert_eq!(summary.matched, 2);
    assert_eq!(summary.matched_offline, 1);
    assert_eq!(summary.matched_online, 1);
    assert_eq!(summary.unmatched, 0);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let rows: Vec<Vec<Data>> = out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(rows[1][2], Data::Float(71001.0));
    assert_eq!(rows[2][2], Data::Float(72002.0));
}

#[test]
fn resolve_facility_id_prefers_profile_over_mapping_default() {
    let profile_with_id = ProfileData {
        username: "yt_27084_admin".into(),
        healthfacilities_id: Some("27084".into()),
        ..Default::default()
    };
    let profile_blank = ProfileData {
        username: "yt_admin".into(),
        healthfacilities_id: Some("   ".into()),
        ..Default::default()
    };

    // Profile wins over mapping default when both are present
    assert_eq!(
        resolve_facility_id(Some(&profile_with_id), Some("99999")),
        Some(("27084".to_string(), FacilitySource::Profile))
    );

    // Falls back to mapping default when profile is missing or has blank facility ID
    assert_eq!(
        resolve_facility_id(None, Some(" 99999 ")),
        Some(("99999".to_string(), FacilitySource::MappingDefault))
    );
    assert_eq!(
        resolve_facility_id(Some(&profile_blank), Some("99999")),
        Some(("99999".to_string(), FacilitySource::MappingDefault))
    );

    // Profile used when mapping default is absent/blank
    assert_eq!(
        resolve_facility_id(Some(&profile_with_id), Some("  ")),
        Some(("27084".to_string(), FacilitySource::Profile))
    );

    // None when neither has a facility ID
    assert_eq!(resolve_facility_id(Some(&profile_blank), None), None);
    assert_eq!(resolve_facility_id(None, Some("")), None);

    // check_facility_readiness reflects Profile > MappingDefault precedence
    let mut cfg = HsskMappingService::new(AppSettings::default())
        .with_workspace_config_dir(None)
        .load_for_mode(&HealthCheckupModule, BatchMode::Create, None)
        .unwrap();
    cfg.defaults
        .medical_record_info
        .insert("healthfacilitiesId".to_string(), json!("99999"));
    assert_eq!(
        check_facility_readiness(BatchMode::Create, Some(&profile_with_id), Some(&cfg)),
        FacilityReadiness::Ready {
            facility_id: "27084".to_string(),
            source: FacilitySource::Profile,
        }
    );
    assert_eq!(
        check_facility_readiness(BatchMode::Create, None, Some(&cfg)),
        FacilityReadiness::Ready {
            facility_id: "99999".to_string(),
            source: FacilitySource::MappingDefault,
        }
    );
}

#[tokio::test]
async fn autofill_online_paginates_past_50_and_detects_page2_duplicate() {
    use wiremock::matchers::body_string_contains;

    struct PagedRecordsResponder {
        page0: Vec<serde_json::Value>,
        page1: Vec<serde_json::Value>,
        total_elements: usize,
        total_pages: usize,
    }

    impl Respond for PagedRecordsResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let page = body["page"].as_u64().unwrap_or(0) as usize;
            let (content, last) = match page {
                0 => (self.page0.clone(), false),
                1 => (self.page1.clone(), true),
                _ => (Vec::new(), true),
            };
            ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "content": content,
                    "totalElements": self.total_elements,
                    "totalPages": self.total_pages,
                    "last": last
                }
            }))
        }
    }

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    // Patient 601: 50 items on page 0 (includes 20/06/2026) + 2 items on page 1 (includes a second 20/06/2026).
    let mut p1_page0: Vec<serde_json::Value> = (0..49)
        .map(|i| {
            json!({
                "medicalRecordId": 80000 + i,
                "examinationDate": format!("{:02}-05-2026", (i % 28) + 1),
            })
        })
        .collect();
    p1_page0.push(json!({
        "medicalRecordId": 80049,
        "examinationDate": "20-06-2026",
    }));
    let p1_page1 = vec![
        json!({
            "medicalRecordId": 80050,
            "examinationDate": "20-06-2026",
        }),
        json!({
            "medicalRecordId": 80051,
            "examinationDate": "21-06-2026",
        }),
    ];

    // Patient 602: 50 items on page 0 (none on 25/06/2026) + 2 items on page 1 (unique match on 25/06/2026).
    let p2_page0: Vec<serde_json::Value> = (0..50)
        .map(|i| {
            json!({
                "medicalRecordId": 81000 + i,
                "examinationDate": format!("{:02}-05-2026", (i % 28) + 1),
            })
        })
        .collect();
    let p2_page1 = vec![
        json!({
            "medicalRecordId": 81050,
            "examinationDate": "24-06-2026",
        }),
        json!({
            "medicalRecordId": 81051,
            "examinationDate": "25-06-2026",
        }),
    ];

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090002001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 601, "citizenIdentification": "079090002001"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090002002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 602, "citizenIdentification": "079090002002"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":601"))
        .respond_with(PagedRecordsResponder {
            page0: p1_page0,
            page1: p1_page1,
            total_elements: 52,
            total_pages: 2,
        })
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":602"))
        .respond_with(PagedRecordsResponder {
            page0: p2_page0,
            page1: p2_page1,
            total_elements: 52,
            total_pages: 2,
        })
        .expect(2)
        .mount(&server)
        .await;

    let input_path = dir.path().join("paginated_online.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[
            ("079090002001", "20/06/2026", Some(72), None),
            ("079090002002", "25/06/2026", Some(74), None),
        ],
    );

    let autofill = HsskAutofillService::new(store, mapping_svc, config.clone());
    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    let summary = autofill
        .autofill_with_mapping_online(&module, &input_path, None, &upd_mapping, &mut client)
        .await
        .unwrap();

    assert_eq!(summary.total_rows, 2);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.matched_online, 1);
    assert_eq!(summary.unmatched, 1);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let rows: Vec<Vec<Data>> = out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(rows[1][3], Data::Empty);
    assert_eq!(rows[2][3], Data::Float(81051.0));
}

#[tokio::test]
async fn autofill_online_refuses_incomplete_truncated_response() {
    use wiremock::matchers::body_string_contains;

    struct TruncatedManyPagesResponder;

    impl Respond for TruncatedManyPagesResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let page = body["page"].as_u64().unwrap_or(0) as usize;
            let content: Vec<serde_json::Value> = (0..50)
                .map(|i| {
                    let id = page * 50 + i + 1;
                    let date = if page == 0 && i == 0 {
                        "17-06-2026".to_string()
                    } else {
                        format!("{:02}-05-2026", (i % 28) + 1)
                    };
                    json!({
                        "medicalRecordId": id,
                        "examinationDate": date,
                    })
                })
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "content": content,
                    "totalElements": 2000,
                    "totalPages": 40,
                    "last": false
                }
            }))
        }
    }

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090003001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 701, "citizenIdentification": "079090003001"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":701"))
        .respond_with(TruncatedManyPagesResponder)
        .expect(20)
        .mount(&server)
        .await;

    let input_path = dir.path().join("truncated_online.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[("079090003001", "17/06/2026", Some(70), None)],
    );

    let autofill = HsskAutofillService::new(store, mapping_svc, config.clone());
    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    let summary = autofill
        .autofill_with_mapping_online(&module, &input_path, None, &upd_mapping, &mut client)
        .await
        .unwrap();

    assert_eq!(summary.total_rows, 1);
    assert_eq!(summary.matched, 0);
    assert_eq!(summary.matched_online, 0);
    assert_eq!(summary.unmatched, 1);
}

#[test]
fn autofill_offline_matches_datetime_default_against_dmy_ledger() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let mut upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();

    // Simulate a mapping.yaml that omits `out_format` on `Ngày khám*`, inheriting
    // ColumnType::Datetime's default `%d/%m/%Y %H:%M:%S` instead of `%d/%m/%Y`.
    upd_mapping
        .columns
        .get_mut("Ngày khám*")
        .unwrap()
        .out_format = "%d/%m/%Y %H:%M:%S".to_string();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store
        .mark_done(
            HC_LEDGER_NS,
            "079090004001|17/06/2026",
            Some("801"),
            Some("91001"),
            100.0,
        )
        .unwrap();

    let input_path = dir.path().join("datetime_cell_offline.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Dữ liệu").unwrap();
        ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
            .unwrap();
        ws.write_string(0, 1, "Ngày khám*").unwrap();
        ws.write_string(0, 2, "Mã hồ sơ").unwrap();
        ws.write_string(0, 3, "Ghi chú giờ").unwrap();

        let dt_fmt = rust_xlsxwriter::Format::new().set_num_format("dd/mm/yyyy hh:mm:ss");
        let excel_dt = rust_xlsxwriter::ExcelDateTime::from_ymd(2026, 6, 17)
            .unwrap()
            .and_hms(9, 30, 0)
            .unwrap();
        ws.write_string(1, 0, "079090004001").unwrap();
        ws.write_datetime_with_format(1, 1, &excel_dt, &dt_fmt)
            .unwrap();
        // Serial 0.5 with datetime format -> calamine decodes as 1899-12-31 12:00:00 (pre-1900 DateTime)
        ws.write_number_with_format(1, 3, 0.5, &dt_fmt).unwrap();
        wb.save(&input_path).unwrap();
    }

    let autofill = HsskAutofillService::new(store, mapping_svc, HsskConfig::default());
    let summary = autofill
        .autofill_with_mapping(&module, &input_path, None, &upd_mapping)
        .unwrap();

    assert_eq!(summary.total_rows, 1);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.matched_offline, 1);
    assert_eq!(summary.unmatched, 0);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let rows: Vec<Vec<Data>> = out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    // Serial 0.5 with datetime format -> calamine decodes as 1899-12-31 12:00:00 (pre-1900 DateTime)
    assert_eq!(rows[1][2], Data::Float(91001.0));
    assert_eq!(rows[1][3], Data::String("1899-12-31 12:00:00".into()));
}

#[tokio::test]
async fn autofill_online_respects_run_lock() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = HsskMappingService::new(settings.clone()).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    let input_path = dir.path().join("lock_check.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[("079090005001", "17/06/2026", Some(72), None)],
    );

    let autofill = HsskAutofillService::new(store, mapping_svc, HsskConfig::default());
    let _held = RunLock::acquire_for_tool(&settings, HSSK_TOOL_ID).unwrap();

    let err = autofill
        .autofill_workbook_online(
            &module,
            &input_path,
            None,
            None,
            Some("test-token"),
            None,
            Some(0.0),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, NexaError::AlreadyRunning));
}

#[tokio::test]
async fn autofill_online_handles_one_based_clamping_server_with_and_without_total_elements() {
    use wiremock::matchers::body_string_contains;

    struct OneBasedClampingResponder {
        page1: Vec<serde_json::Value>,
        page2: Vec<serde_json::Value>,
        include_meta: bool,
    }

    impl Respond for OneBasedClampingResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let page = body["page"].as_u64().unwrap_or(0) as usize;
            let (content, last) = match page {
                0 | 1 => (self.page1.clone(), false),
                2 => (self.page2.clone(), true),
                _ => (Vec::new(), true),
            };
            if self.include_meta {
                ResponseTemplate::new(200).set_body_json(json!({
                    "data": {
                        "content": content,
                        "totalElements": self.page1.len() + self.page2.len(),
                        "totalPages": 2,
                        "last": last,
                    }
                }))
            } else {
                ResponseTemplate::new(200).set_body_json(json!({
                    "data": {
                        "content": content,
                    }
                }))
            }
        }
    }

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    // Patient 901 (with totalElements/totalPages): duplicate 20/06/2026 spans page 1 and page 2.
    let mut pa_page1: Vec<serde_json::Value> = (0..49)
        .map(|i| {
            json!({
                "medicalRecordId": 90000 + i,
                "examinationDate": format!("{:02}-05-2026", (i % 28) + 1),
            })
        })
        .collect();
    pa_page1.push(json!({
        "medicalRecordId": 90049,
        "examinationDate": "20-06-2026",
    }));
    let pa_page2 = vec![
        json!({
            "medicalRecordId": 90050,
            "examinationDate": "20-06-2026",
        }),
        json!({
            "medicalRecordId": 90051,
            "examinationDate": "21-06-2026",
        }),
    ];

    // Patient 902 (without pagination metadata): unique match on 25/06/2026 lives on page 2.
    let pb_page1: Vec<serde_json::Value> = (0..50)
        .map(|i| {
            json!({
                "medicalRecordId": 91000 + i,
                "examinationDate": format!("{:02}-05-2026", (i % 28) + 1),
            })
        })
        .collect();
    let pb_page2 = vec![
        json!({
            "medicalRecordId": 91050,
            "examinationDate": "24-06-2026",
        }),
        json!({
            "medicalRecordId": 91051,
            "examinationDate": "25-06-2026",
        }),
    ];

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090006001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 901, "citizenIdentification": "079090006001"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090006002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 902, "citizenIdentification": "079090006002"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":901"))
        .respond_with(OneBasedClampingResponder {
            page1: pa_page1,
            page2: pa_page2,
            include_meta: true,
        })
        .expect(3)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":902"))
        .respond_with(OneBasedClampingResponder {
            page1: pb_page1,
            page2: pb_page2,
            include_meta: false,
        })
        .expect(3)
        .mount(&server)
        .await;

    let input_path = dir.path().join("one_based_clamping.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[
            ("079090006001", "20/06/2026", Some(72), None),
            ("079090006002", "25/06/2026", Some(74), None),
        ],
    );

    let autofill = HsskAutofillService::new(store, mapping_svc, config.clone());
    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    let summary = autofill
        .autofill_with_mapping_online(&module, &input_path, None, &upd_mapping, &mut client)
        .await
        .unwrap();

    assert_eq!(summary.total_rows, 2);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.matched_online, 1);
    assert_eq!(summary.unmatched, 1);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let rows: Vec<Vec<Data>> = out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(rows[1][3], Data::Empty);
    assert_eq!(rows[2][3], Data::Float(91051.0));
}

#[tokio::test]
async fn autofill_online_handles_strict_one_based_empty_page0() {
    use wiremock::matchers::body_string_contains;

    struct StrictOneBasedResponder {
        page1: Vec<serde_json::Value>,
        page2: Vec<serde_json::Value>,
    }

    impl Respond for StrictOneBasedResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let page = body["page"].as_u64().unwrap_or(0) as usize;
            let content = match page {
                1 => self.page1.clone(),
                2 => self.page2.clone(),
                _ => Vec::new(),
            };
            ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "content": content,
                }
            }))
        }
    }

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    let pa_page1: Vec<serde_json::Value> = (0..50)
        .map(|i| {
            json!({
                "medicalRecordId": 92000 + i,
                "examinationDate": format!("{:02}-05-2026", (i % 28) + 1),
            })
        })
        .collect();
    let pa_page2 = vec![
        json!({
            "medicalRecordId": 92050,
            "examinationDate": "24-06-2026",
        }),
        json!({
            "medicalRecordId": 92051,
            "examinationDate": "25-06-2026",
        }),
    ];

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090007001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 911, "citizenIdentification": "079090007001"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090007002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 912, "citizenIdentification": "079090007002"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":911"))
        .respond_with(StrictOneBasedResponder {
            page1: pa_page1,
            page2: pa_page2,
        })
        .expect(3)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":912"))
        .respond_with(StrictOneBasedResponder {
            page1: Vec::new(),
            page2: Vec::new(),
        })
        .expect(2)
        .mount(&server)
        .await;

    let input_path = dir.path().join("strict_one_based.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[
            ("079090007001", "25/06/2026", Some(72), None),
            ("079090007002", "26/06/2026", Some(74), None),
        ],
    );

    let autofill = HsskAutofillService::new(store, mapping_svc, config.clone());
    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    let summary = autofill
        .autofill_with_mapping_online(&module, &input_path, None, &upd_mapping, &mut client)
        .await
        .unwrap();

    assert_eq!(summary.total_rows, 2);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.matched_online, 1);
    assert_eq!(summary.unmatched, 1);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let rows: Vec<Vec<Data>> = out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(rows[1][3], Data::Float(92051.0));
    assert_eq!(rows[2][3], Data::Empty);
}

#[tokio::test]
async fn autofill_online_fails_closed_on_repeated_full_pages_without_total_elements() {
    use wiremock::matchers::body_string_contains;

    struct RepeatedFullPageResponder;

    impl Respond for RepeatedFullPageResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            let mut content: Vec<serde_json::Value> = (0..49)
                .map(|i| {
                    json!({
                        "medicalRecordId": 93000 + i,
                        "examinationDate": format!("{:02}-05-2026", (i % 28) + 1),
                    })
                })
                .collect();
            content.push(json!({
                "medicalRecordId": 93049,
                "examinationDate": "17-06-2026",
            }));
            ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "content": content,
                }
            }))
        }
    }

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());
    let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
    let module = HealthCheckupModule;
    let upd_mapping = mapping_svc
        .load_for_mode(&module, BatchMode::Update, None)
        .unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    Mock::given(method("POST"))
        .and(path(SEARCH_PATH))
        .and(body_string_contains("079090008001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"content": [{"patientId": 921, "citizenIdentification": "079090008001"}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MEDICAL_RECORDS_GET_ALL_PATH))
        .and(body_string_contains("\"patientId\":921"))
        .respond_with(RepeatedFullPageResponder)
        .expect(3)
        .mount(&server)
        .await;

    let input_path = dir.path().join("repeated_full_pages.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[("079090008001", "17/06/2026", Some(70), None)],
    );

    let autofill = HsskAutofillService::new(store, mapping_svc, config.clone());
    let mut client =
        HsskApiClient::new("test-token", config, CancellationToken::new(), None).unwrap();
    let summary = autofill
        .autofill_with_mapping_online(&module, &input_path, None, &upd_mapping, &mut client)
        .await
        .unwrap();

    assert_eq!(summary.total_rows, 1);
    assert_eq!(summary.matched, 0);
    assert_eq!(summary.matched_online, 0);
    assert_eq!(summary.unmatched, 1);

    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    let rows: Vec<Vec<Data>> = out_wb
        .worksheet_range("Dữ liệu")
        .unwrap()
        .rows()
        .map(|r| r.to_vec())
        .collect();
    assert_eq!(rows[1][3], Data::Empty);
}

#[tokio::test]
async fn run_batch_auto_heals_cached_profile_missing_facility_and_blocks_persistent_none() {
    use nexa_platform::events::RowStatus;
    use nexa_platform::secrets::SecretStore;
    use nexa_tool_hssk::{LiveConfirmation, load_profile, save_profile};
    use zeroize::Zeroizing;

    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let config = make_fast_config(&server.uri());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    let secrets = Arc::new(InMemorySecretStore::new());
    let token_str = "tok-auto-heal-test";
    hssk_vault(&settings, Arc::clone(&secrets))
        .save_json_secret(
            HSSK_TOKEN_SECRET_KEY,
            &TokenData::from_token(token_str, None),
        )
        .unwrap();
    let secrets: Arc<dyn SecretStore> = secrets;

    // Seed cached profile.json WITHOUT healthfacilities_id.
    let stale_profile = ProfileData {
        display_name: "Trạm Y tế Stale".to_string(),
        username: "stale_user_without_code".to_string(),
        healthfacilities_id: None,
        ..Default::default()
    };
    save_profile(&settings, &stale_profile).unwrap();
    assert_eq!(
        load_profile(&settings).and_then(|p| p.healthfacilities_id),
        None
    );

    let xlsx = dir.path().join("column_dc_heal.xlsx");
    write_health_checkup_facility_workbook(&xlsx, &[Some("99999")]);

    let svc = HsskBatchService::with_backends(
        settings.clone(),
        config,
        ModuleRegistry::with_builtin_modules(),
        store,
        secrets,
    )
    .with_mapping_service(
        HsskMappingService::new(settings.clone()).with_workspace_config_dir(None),
    );

    let make_live_req = || BatchRunRequest {
        module_id: DEFAULT_MODULE_ID.to_string(),
        batch_mode: BatchMode::Create,
        input_path: xlsx.clone(),
        explicit_mapping: None,
        execution_mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        delay_override: None,
        retry_pending: false,
        reset_ledger: false,
        token: Some(Zeroizing::new(token_str.to_string())),
        token_exp_unix: None,
        profile: None,
        cancel: CancellationToken::new(),
    };

    // The missing-profile guard must examine exactly the rows the runner will process.
    // This path uses an inert transport and cannot send a patient request.
    let mut no_network = nexa_tool_hssk::NoopTransport;
    let mut limited = make_live_req();
    limited.limit = Some(0);
    let empty = svc
        .run_batch_with_transport(limited, &mut no_network, Callbacks::default())
        .await
        .unwrap();
    assert_eq!(empty.summary.total, 0);

    let mut limited = make_live_req();
    limited.limit = Some(1);
    let rejected = svc
        .run_batch_with_transport(limited, &mut no_network, Callbacks::default())
        .await
        .unwrap_err();
    assert!(matches!(rejected, NexaError::Config(msg) if msg.contains("Column DC")));

    // 1. When sys-users still returns healthfacilitiesId: null, Live Create fails closed.
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Trạm Y tế Stale",
                "username": "stale_user_without_code",
                "healthfacilitiesId": null
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let err = svc
        .run_batch(make_live_req(), Callbacks::default())
        .await
        .unwrap_err();
    assert!(
        matches!(err, NexaError::Config(ref msg) if msg.contains("Column DC")),
        "expected NexaError::Config mentioning Column DC when sys-users omits healthfacilitiesId, got {err:?}"
    );

    // 2. When sys-users returns healthfacilitiesId: "27084", run_batch auto-heals profile.json,
    //    persists it, and enforces Column DC ("99999" != "27084") before any patient POST.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Trạm Y tế 27084",
                "username": "yt_27084_u",
                "healthfacilitiesId": "27084"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let out = svc
        .run_batch(make_live_req(), Callbacks::default())
        .await
        .unwrap();
    assert_eq!(out.summary.count(RowStatus::Invalid), 1);
    assert_eq!(
        out.results[0].msgs[0].code,
        MessageCode::RowFacilityMismatch
    );
    assert_eq!(out.results[0].msgs[0].str_param("excel"), "99999");
    assert_eq!(out.results[0].msgs[0].str_param("account"), "27084");

    let healed = load_profile(&settings).expect("healed profile.json must be persisted");
    assert_eq!(healed.healthfacilities_id.as_deref(), Some("27084"));
}
