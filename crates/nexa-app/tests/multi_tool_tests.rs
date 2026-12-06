//! Multi-tool isolation, cross-tool history, auth lifecycle, and tool management E2E tests.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64_url_helper::make_test_jwt;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use nexa_app::{
    AppRuntime, HistoryService, ManagedToolSnapshot, MoveDirection, ToolManagementService,
    ToolRegistry, ToolResetScope,
};
use nexa_batch::mode::{ExecutionMode, LiveConfirmation};
use nexa_batch::operation::{BatchMode, BatchOperation, CoercedRow, PreparedRow, SendOutcome};
use nexa_batch::runner::{BatchRunner, Callbacks, RunOptions};
use nexa_batch::{NoopTransport, RunLock};
use nexa_platform::api::client::ThrottledApiClient;
use nexa_platform::api::transport::DynTransport;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::{Language, RowStatus};
use nexa_platform::http::HttpThrottleConfig;
use nexa_platform::secrets::{
    InMemorySecretStore, ProviderSecretVault, SecretStore, TokenData, decode_exp, mask,
};
use nexa_platform::storage::{
    FAILED_ROWS_FILENAME, LedgerState, RunFilter, RunRecord, SqliteStore, StateStore,
    ledger_namespace,
};
use nexa_platform::ui_settings::UiSettings;
use nexa_sdk::{
    AuthRequirement, NexaTool, ToolAuthStatus, ToolCapabilities, ToolCategory, ToolContext,
    ToolDescriptor, ToolIcon, WorkflowDescriptor,
};
use nexa_tabular::excel::export_writer::{ExportFormat, ExportWriter};
use nexa_tabular::excel::reader::RawRow;
use nexa_tabular::mapping::{
    ColumnSpec, ColumnType, ComputedSpec, DefaultsSpec, IdentifierSpec, MappingConfig, SearchSpec,
};
use nexa_tabular::schema::{
    ExampleVal, ExportSource, FieldDefault, FieldGroup, FieldKind, FieldMeta, FieldSection,
    RecordSchema, field_by_id_from_fields, patient_detail_targets_from_fields,
    record_info_targets_from_fields,
};
use nexa_tool_hssk::{HSSK_TOOL_ID, HsskConfig, HsskTool, ProfileData};

mod base64_url_helper {
    /// Encode a minimal unsigned JWT `header.payload.sig` carrying `{"exp": exp}` using standard
    /// base64url (no padding) so `nexa_platform::secrets::decode_exp` parses it without adding a
    /// direct `base64` dev-dependency.
    pub fn make_test_jwt(exp: i64) -> String {
        let header = encode_b64url(br#"{"alg":"HS256","typ":"JWT"}"#);
        let payload_json = format!(r#"{{"sub":"test-user","exp":{exp}}}"#);
        let payload = encode_b64url(payload_json.as_bytes());
        format!("{header}.{payload}.sig")
    }

    fn encode_b64url(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
            let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
            }
            if chunk.len() > 2 {
                out.push(TABLE[(n & 0x3F) as usize] as char);
            }
        }
        out
    }
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn test_settings(tmp: &TempDir) -> AppSettings {
    AppSettings::with_dirs(tmp.path().join("data"), tmp.path().join("config"))
}

fn fast_throttle() -> HttpThrottleConfig {
    HttpThrottleConfig {
        request_delay: 0.0,
        jitter: 0.0,
        max_retries: 0,
        backoff_base: 0.0,
        backoff_cap: 0.0,
        circuit_breaker_threshold: 5,
        connect_timeout: 5.0,
        read_timeout: 5.0,
    }
}

// ── Mock NexaTool implementations ────────────────────────────────────────────

struct MockOfflineTool {
    id: &'static str,
    cli: &'static str,
    category: ToolCategory,
    name: &'static str,
}

impl MockOfflineTool {
    const fn new(
        id: &'static str,
        cli: &'static str,
        category: ToolCategory,
        name: &'static str,
    ) -> Self {
        Self {
            id,
            cli,
            category,
            name,
        }
    }
}

impl NexaTool for MockOfflineTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            id: self.id,
            cli_command: self.cli,
            category: self.category,
            icon: ToolIcon::WandSparkles,
            auth: AuthRequirement::None,
            capabilities: ToolCapabilities {
                runs_offline: true,
                uses_network: false,
                supports_batch_jobs: true,
                records_run_history: true,
                has_cli: true,
                has_gui: true,
            },
        }
    }

    fn display_name(&self, _lang: Language) -> &'static str {
        self.name
    }

    fn description(&self, _lang: Language) -> &'static str {
        "Standalone offline utility requiring no login"
    }

    fn workflows(&self, _lang: Language) -> Vec<WorkflowDescriptor> {
        vec![WorkflowDescriptor {
            id: "clean".to_string(),
            display_name: "Clean Workbook".to_string(),
            description: "Normalize text rows offline".to_string(),
            icon: ToolIcon::FileSpreadsheet,
        }]
    }
}

struct MockPortalTool {
    id: &'static str,
    cli: &'static str,
    provider_id: &'static str,
    name: &'static str,
}

impl MockPortalTool {
    const fn new(
        id: &'static str,
        cli: &'static str,
        provider_id: &'static str,
        name: &'static str,
    ) -> Self {
        Self {
            id,
            cli,
            provider_id,
            name,
        }
    }
}

impl NexaTool for MockPortalTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            id: self.id,
            cli_command: self.cli,
            category: ToolCategory::PortalIntegrations,
            icon: ToolIcon::Globe,
            auth: AuthRequirement::Provider {
                provider_id: self.provider_id,
                provider_name: self.name,
                supports_offline_work: false,
            },
            capabilities: ToolCapabilities {
                runs_offline: false,
                uses_network: true,
                supports_batch_jobs: true,
                records_run_history: true,
                has_cli: true,
                has_gui: true,
            },
        }
    }

    fn display_name(&self, _lang: Language) -> &'static str {
        self.name
    }

    fn description(&self, _lang: Language) -> &'static str {
        "External mock portal integration"
    }

    fn workflows(&self, _lang: Language) -> Vec<WorkflowDescriptor> {
        vec![WorkflowDescriptor {
            id: "submit".to_string(),
            display_name: "Submit Items".to_string(),
            description: "Push items to mock portal".to_string(),
            icon: ToolIcon::Globe,
        }]
    }

    fn auth_status(&self, ctx: &ToolContext) -> ToolAuthStatus {
        let vault = ProviderSecretVault::new(&ctx.settings, ctx.secrets.clone(), self.provider_id);
        let Some(token_data) = vault.load_json_secret::<TokenData>("token") else {
            return ToolAuthStatus::SignedOut;
        };
        let exp = token_data.exp.or_else(|| decode_exp(&token_data.token));
        let now = now_unix_secs();
        let identity = Some(mask(&token_data.token));
        match exp {
            Some(e) if e - now <= 60 => ToolAuthStatus::Expired { identity },
            Some(e) => ToolAuthStatus::Authenticated {
                identity,
                organization: Some(self.name.to_string()),
                expires_in_secs: Some(e - now),
            },
            None => ToolAuthStatus::Authenticated {
                identity,
                organization: Some(self.name.to_string()),
                expires_in_secs: None,
            },
        }
    }

    fn clear_session(&self, ctx: &ToolContext) -> Result<(), NexaError> {
        let vault = ProviderSecretVault::new(&ctx.settings, ctx.secrets.clone(), self.provider_id);
        vault.clear_secret("token")?;
        vault.clear_metadata("profile")?;
        Ok(())
    }
}

// ── Minimal tabular schema & operations for offline & portal batch tests ─────

static SIMPLE_FIELDS: &[FieldMeta] = &[
    FieldMeta {
        id: "item_key",
        api_path: "itemKey",
        section: FieldSection::Identifier,
        group: FieldGroup::PatientId,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Ma",
        label_en: "Key",
        hint_vi: "",
        range_label_vi: "",
        examples: [ExampleVal::str("K1"), ExampleVal::str("K2")],
    },
    FieldMeta {
        id: "raw_text",
        api_path: "rawText",
        section: FieldSection::RecordInfo,
        group: FieldGroup::General,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Noi dung",
        label_en: "Text",
        hint_vi: "",
        range_label_vi: "",
        examples: [ExampleVal::str("hello"), ExampleVal::str("world")],
    },
];

struct SimpleSchema(&'static str);

impl RecordSchema for SimpleSchema {
    fn module_id(&self) -> &'static str {
        self.0
    }

    fn fields(&self) -> &'static [FieldMeta] {
        SIMPLE_FIELDS
    }

    fn record_info_targets(&self) -> HashSet<&'static str> {
        record_info_targets_from_fields(SIMPLE_FIELDS)
    }

    fn patient_detail_targets(&self) -> HashSet<&'static str> {
        patient_detail_targets_from_fields(SIMPLE_FIELDS)
    }

    fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
        field_by_id_from_fields(SIMPLE_FIELDS, id)
    }

    fn validate_payload(&self, _payload: &Value) -> Result<(), NexaError> {
        Ok(())
    }
}

fn simple_mapping() -> MappingConfig {
    let mut columns = IndexMap::new();
    columns.insert(
        "Key".to_string(),
        ColumnSpec {
            target: "itemKey".to_string(),
            col_type: ColumnType::Str,
            required: true,
            out_format: "%d/%m/%Y %H:%M:%S".to_string(),
            default_time: None,
            options: Vec::new(),
            strict: None,
        },
    );
    columns.insert(
        "Text".to_string(),
        ColumnSpec {
            target: "rawText".to_string(),
            col_type: ColumnType::Str,
            required: false,
            out_format: "%d/%m/%Y %H:%M:%S".to_string(),
            default_time: None,
            options: Vec::new(),
            strict: None,
        },
    );
    MappingConfig {
        sheet: Some("Dữ liệu".to_string()),
        header_row: 1,
        identifier: IdentifierSpec {
            column: "Key".to_string(),
        },
        columns,
        computed: ComputedSpec::default(),
        search: SearchSpec::default(),
        defaults: DefaultsSpec::default(),
    }
}

fn write_simple_workbook(path: &std::path::Path, rows: &[(&str, &str)]) {
    let mut writer = ExportWriter::create(
        path,
        ExportFormat::Xlsx,
        SIMPLE_FIELDS.to_vec(),
        Language::En,
    )
    .expect("create ExportWriter");
    for (k, t) in rows {
        let mut map = BTreeMap::new();
        map.insert("item_key".to_string(), Value::String((*k).to_string()));
        map.insert("raw_text".to_string(), Value::String((*t).to_string()));
        writer.write_row(&map).expect("write row");
    }
    writer.finish().expect("finish workbook");
}

struct OfflineCleanOp {
    processed: Vec<(String, String)>,
}

impl OfflineCleanOp {
    fn new() -> Self {
        Self {
            processed: Vec::new(),
        }
    }
}

impl BatchOperation for OfflineCleanOp {
    fn tool_id(&self) -> &'static str {
        "offline-cleaner"
    }

    fn workflow_id(&self) -> &'static str {
        "clean"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Create
    }

    fn uses_ledger(&self) -> bool {
        true
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        row.raw_strings
            .get("Key")
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    fn prepare_row<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 mut self,
        row: &'life1 CoercedRow,
        _transport: DynTransport<'life2>,
    ) -> Pin<Box<dyn Future<Output = Result<PreparedRow, NexaError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let key = row
                .values
                .get("itemKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cleaned = row
                .values
                .get("rawText")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_uppercase();
            let payload = json!({ "itemKey": key, "cleanedText": cleaned });
            Ok(
                PreparedRow::ready(row.row_index, Some(key.clone()), key, payload)
                    .with_who(cleaned),
            )
        })
    }

    fn execute_send<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 mut self,
        prepared: &'life1 PreparedRow,
        _transport: DynTransport<'life2>,
    ) -> Pin<Box<dyn Future<Output = Result<SendOutcome, NexaError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let key = prepared.dedup_key.clone();
            let cleaned = prepared
                .payload
                .get("cleanedText")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            self.processed.push((key.clone(), cleaned));
            Ok(SendOutcome::new(Some(Value::String(format!(
                "CLEAN-{key}"
            )))))
        })
    }
}

struct MockPortalSubmitOp;

impl BatchOperation for MockPortalSubmitOp {
    fn tool_id(&self) -> &'static str {
        "mock-portal"
    }

    fn workflow_id(&self) -> &'static str {
        "submit"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Create
    }

    fn uses_ledger(&self) -> bool {
        true
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        row.raw_strings
            .get("Key")
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    fn prepare_row<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 mut self,
        row: &'life1 CoercedRow,
        _transport: DynTransport<'life2>,
    ) -> Pin<Box<dyn Future<Output = Result<PreparedRow, NexaError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let key = row
                .values
                .get("itemKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let text = row
                .values
                .get("rawText")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let payload = json!({ "itemKey": key, "rawText": text });
            Ok(PreparedRow::ready(row.row_index, Some(key.clone()), key, payload).with_who(text))
        })
    }

    fn execute_send<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 mut self,
        prepared: &'life1 PreparedRow,
        transport: DynTransport<'life2>,
    ) -> Pin<Box<dyn Future<Output = Result<SendOutcome, NexaError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let resp = transport
                .post_json("/api/v1/items", &prepared.payload)
                .await?;
            let record_id = resp.get("id").cloned();
            Ok(SendOutcome::new(record_id))
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct MockCleanerPrefs {
    uppercase: bool,
    trim_whitespace: bool,
}

fn snapshot_ids(snaps: &[ManagedToolSnapshot]) -> Vec<&'static str> {
    snaps.iter().map(ManagedToolSnapshot::id).collect()
}

// ── Test 1: ToolRegistry category grouping & HistoryService cross-tool filtering ──

#[test]
fn registry_category_grouping_and_cross_tool_history_filtering() {
    let tmp = TempDir::new().expect("tempdir");
    let settings = test_settings(&tmp);
    let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
    let secrets: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());

    let mut registry = ToolRegistry::with_builtin_tools();
    registry.register(Arc::new(MockOfflineTool::new(
        "offline-cleaner",
        "clean",
        ToolCategory::LocalUtilities,
        "Offline Cleaner",
    )));
    registry.register(Arc::new(MockPortalTool::new(
        "mock-portal",
        "mock-portal",
        "mock-portal",
        "Mock Portal",
    )));
    registry.register(Arc::new(MockOfflineTool::new(
        "report-export",
        "export",
        ToolCategory::DataAndReports,
        "Report Exporter",
    )));

    assert_eq!(registry.len(), 4);
    assert!(!registry.is_empty());
    assert_eq!(
        registry.ids(),
        vec!["hssk", "offline-cleaner", "mock-portal", "report-export"]
    );
    assert!(registry.get(HSSK_TOOL_ID).is_some());
    assert!(matches!(
        registry.resolve("unknown-tool"),
        Err(NexaError::UnknownTool { tool_id, available })
            if tool_id == "unknown-tool" && available.contains("hssk")
    ));

    let portals: Vec<&str> = registry
        .list_by_category(ToolCategory::PortalIntegrations)
        .into_iter()
        .map(|t| t.descriptor().id)
        .collect();
    assert_eq!(portals, vec!["hssk", "mock-portal"]);

    let locals: Vec<&str> = registry
        .list_by_category(ToolCategory::LocalUtilities)
        .into_iter()
        .map(|t| t.descriptor().id)
        .collect();
    assert_eq!(locals, vec!["offline-cleaner"]);

    let reports: Vec<&str> = registry
        .list_by_category(ToolCategory::DataAndReports)
        .into_iter()
        .map(|t| t.descriptor().id)
        .collect();
    assert_eq!(reports, vec!["report-export"]);

    let runtime = AppRuntime::with_backends_and_registry(
        settings,
        store.clone(),
        secrets,
        HsskConfig::default(),
        registry,
    );

    // Create on-disk artifacts for HSSK run so HistoryService::resolve_artifacts finds them.
    let hssk_run_dir = tmp.path().join("runs/hssk_run_1");
    fs::create_dir_all(&hssk_run_dir).expect("mkdir");
    fs::write(hssk_run_dir.join("results.xlsx"), b"xlsx").expect("write results.xlsx");
    fs::write(hssk_run_dir.join(FAILED_ROWS_FILENAME), b"failed").expect("write failed_rows.xlsx");
    fs::write(hssk_run_dir.join("results.csv"), b"csv").expect("write results.csv");
    fs::write(hssk_run_dir.join("events.jsonl"), b"{}\n").expect("write events.jsonl");
    fs::write(hssk_run_dir.join("run_meta.json"), b"{}").expect("write run_meta.json");

    let cleaner_run_dir = tmp.path().join("runs/cleaner_run_1");
    fs::create_dir_all(&cleaner_run_dir).expect("mkdir");
    fs::write(cleaner_run_dir.join("results.xlsx"), b"xlsx").expect("write results.xlsx");

    let portal_run_dir = tmp.path().join("runs/portal_run_1");
    fs::create_dir_all(&portal_run_dir).expect("mkdir");

    let mk_run = |id: &str,
                  tool_id: &str,
                  workflow_id: &str,
                  dry_run: bool,
                  started_at: &str,
                  run_dir: &std::path::Path,
                  has_failed: bool| RunRecord {
        id: id.to_string(),
        tool_id: tool_id.to_string(),
        workflow_id: workflow_id.to_string(),
        kind: "create".to_string(),
        dry_run,
        started_at: started_at.to_string(),
        finished_at: Some(started_at.to_string()),
        duration_ms: 120,
        total_rows: 5,
        ok_count: if has_failed { 4 } else { 5 },
        failed_count: i64::from(has_failed),
        skipped_count: 0,
        aborted: false,
        abort_reason: String::new(),
        run_dir: run_dir.display().to_string(),
        has_results_xlsx: run_dir.join("results.xlsx").is_file(),
        has_failed_rows_xlsx: has_failed,
    };

    store
        .record_run(&mk_run(
            "run-1",
            "hssk",
            "health-checkup",
            false,
            "2026-12-05T10:00:00",
            &hssk_run_dir,
            true,
        ))
        .expect("record hssk run");
    store
        .record_run(&mk_run(
            "run-2",
            "offline-cleaner",
            "clean",
            true,
            "2026-12-05T11:00:00",
            &cleaner_run_dir,
            false,
        ))
        .expect("record cleaner run");
    store
        .record_run(&mk_run(
            "run-3",
            "mock-portal",
            "submit",
            false,
            "2026-12-05T12:00:00",
            &portal_run_dir,
            false,
        ))
        .expect("record portal run");

    let history: &HistoryService = runtime.history();

    let all = history.list_runs(&RunFilter::default()).expect("list all");
    let all_ids: Vec<&str> = all.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(all_ids, vec!["run-3", "run-2", "run-1"]);

    let hssk_entries = history
        .list_runs_with_artifacts(&RunFilter {
            tool_id: Some("hssk".to_string()),
            ..Default::default()
        })
        .expect("list hssk");
    assert_eq!(hssk_entries.len(), 1);
    assert_eq!(hssk_entries[0].record.workflow_id, "health-checkup");
    assert!(hssk_entries[0].artifacts.results_xlsx.is_some());
    assert_eq!(
        hssk_entries[0]
            .artifacts
            .failed_rows_xlsx
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str()),
        Some(FAILED_ROWS_FILENAME)
    );
    assert!(hssk_entries[0].artifacts.results_csv.is_some());
    assert!(hssk_entries[0].artifacts.events_jsonl.is_some());
    assert!(hssk_entries[0].artifacts.run_meta_json.is_some());

    let cleaner_entries = history
        .list_runs_with_artifacts(&RunFilter {
            tool_id: Some("offline-cleaner".to_string()),
            dry_run: Some(true),
            ..Default::default()
        })
        .expect("list cleaner");
    assert_eq!(cleaner_entries.len(), 1);
    assert_eq!(cleaner_entries[0].record.id, "run-2");
    assert!(cleaner_entries[0].artifacts.results_xlsx.is_some());
    assert!(cleaner_entries[0].artifacts.failed_rows_xlsx.is_none());

    let live_runs = history
        .list_runs(&RunFilter {
            dry_run: Some(false),
            ..Default::default()
        })
        .expect("list live");
    assert_eq!(live_runs.len(), 2);
}

// ── Test 2: HsskTool::auth_status lifecycle + clear_session vs offline NotRequired ──

#[test]
fn hssk_auth_status_lifecycle_and_clear_session_vs_offline_not_required() {
    let tmp = TempDir::new().expect("tempdir");
    let settings = test_settings(&tmp);
    let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
    let secrets = Arc::new(InMemorySecretStore::new());

    let mut registry = ToolRegistry::with_builtin_tools();
    let offline = Arc::new(MockOfflineTool::new(
        "offline-cleaner",
        "clean",
        ToolCategory::LocalUtilities,
        "Offline Cleaner",
    ));
    registry.register(offline.clone());

    let runtime = AppRuntime::with_backends_and_registry(
        settings.clone(),
        store,
        secrets.clone(),
        HsskConfig::default(),
        registry,
    );

    let ctx = runtime.context();
    let hssk_tool = HsskTool::new();

    // Offline tool requires no authentication.
    assert_eq!(offline.auth_status(ctx), ToolAuthStatus::NotRequired);
    offline
        .clear_session(ctx)
        .expect("offline clear_session ok");

    // HSSK starts SignedOut with zero network calls.
    assert_eq!(hssk_tool.auth_status(ctx), ToolAuthStatus::SignedOut);

    // Persist valid JWT token + profile metadata into ProviderSecretVault("hssk").
    let vault = ProviderSecretVault::new(&settings, secrets.clone(), HSSK_TOOL_ID);
    let future_exp = now_unix_secs() + 3600;
    let valid_token = TokenData::from_token(make_test_jwt(future_exp), Some(future_exp));
    vault
        .save_json_secret("token", &valid_token)
        .expect("save valid token");

    let profile = ProfileData {
        display_name: "BS. Nguyen Van A".to_string(),
        username: "doctor_nguyen_01".to_string(),
        healthfacilities_id: Some("01001".to_string()),
        role_type: Some("1".to_string()),
        doctor_id: Some("42".to_string()),
        ..ProfileData::default()
    };
    vault
        .save_metadata("profile", &profile)
        .expect("save profile");

    match hssk_tool.auth_status(ctx) {
        ToolAuthStatus::Authenticated {
            identity,
            organization,
            expires_in_secs,
        } => {
            let ident = identity.expect("masked identity present");
            assert_eq!(ident, mask("doctor_nguyen_01"));
            assert!(
                !ident.contains("doctor_nguyen_01"),
                "raw username must never leak in auth_status identity"
            );
            assert!(
                organization.is_some(),
                "organization populated from profile"
            );
            assert!(
                expires_in_secs.is_some_and(|secs| secs > 0),
                "positive TTL expected"
            );
        }
        other => panic!("expected Authenticated, got {other:?}"),
    }

    // Expired JWT transitions to Expired while still preserving masked identity.
    let past_exp = now_unix_secs() - 600;
    let expired_token = TokenData::from_token(make_test_jwt(past_exp), Some(past_exp));
    vault
        .save_json_secret("token", &expired_token)
        .expect("save expired token");

    match hssk_tool.auth_status(ctx) {
        ToolAuthStatus::Expired { identity } => {
            assert_eq!(identity, Some(mask("doctor_nguyen_01")));
        }
        other => panic!("expected Expired, got {other:?}"),
    }

    // clear_session removes both token and cached profile and returns to SignedOut.
    hssk_tool.clear_session(ctx).expect("clear hssk session");
    assert_eq!(hssk_tool.auth_status(ctx), ToolAuthStatus::SignedOut);
    assert!(vault.load_json_secret::<TokenData>("token").is_none());
    assert!(vault.load_metadata::<ProfileData>("profile").is_none());
}

// ── Test 3: ToolManagementService enable/pin/reorder/lock-guard/non-destructive reset ──

#[test]
fn tool_management_enable_pin_reorder_lock_guard_and_non_destructive_reset() {
    let tmp = TempDir::new().expect("tempdir");
    let settings = test_settings(&tmp);
    let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
    let secrets = Arc::new(InMemorySecretStore::new());

    let mut registry = ToolRegistry::with_builtin_tools();
    registry.register(Arc::new(MockPortalTool::new(
        "portal-b", "portal-b", "portal-b", "Portal B",
    )));
    registry.register(Arc::new(MockPortalTool::new(
        "portal-c", "portal-c", "portal-c", "Portal C",
    )));
    registry.register(Arc::new(MockOfflineTool::new(
        "offline-cleaner",
        "clean",
        ToolCategory::LocalUtilities,
        "Offline Cleaner",
    )));

    let runtime = AppRuntime::with_backends_and_registry(
        settings.clone(),
        store.clone(),
        secrets.clone(),
        HsskConfig::default(),
        registry,
    );
    let mgr: &ToolManagementService = runtime.tool_manager();

    // 1. Newly registered tools default to enabled with no SQLite rows.
    assert!(store.list_tool_preferences().expect("prefs").is_empty());
    assert!(mgr.is_enabled("hssk").expect("hssk enabled"));
    assert!(mgr.is_enabled("portal-b").expect("portal-b enabled"));
    assert!(mgr.is_enabled("offline-cleaner").expect("cleaner enabled"));
    mgr.ensure_enabled("hssk").expect("ensure_enabled ok");
    assert!(matches!(
        mgr.ensure_enabled("nonexistent"),
        Err(NexaError::UnknownTool { .. })
    ));

    // Initial deterministic ordering by sidebar group & registration index.
    let initial = mgr.list_snapshots(Language::En).expect("snapshots");
    assert_eq!(
        snapshot_ids(&initial),
        vec!["hssk", "portal-b", "portal-c", "offline-cleaner"]
    );

    // 2. Reordering across 3 peers in PortalIntegrations normalizes dense 0..N sort_order.
    assert_eq!(
        mgr.can_move_in_sidebar("hssk").expect("can_move"),
        (false, true)
    );
    assert_eq!(
        mgr.can_move_in_sidebar("portal-b").expect("can_move"),
        (true, true)
    );
    assert_eq!(
        mgr.can_move_in_sidebar("portal-c").expect("can_move"),
        (true, false)
    );

    assert!(
        !mgr.move_in_sidebar("hssk", MoveDirection::Up)
            .expect("boundary up")
    );
    assert!(
        !mgr.move_in_sidebar("portal-c", MoveDirection::Down)
            .expect("boundary down")
    );
    assert!(
        mgr.move_in_sidebar("portal-c", MoveDirection::Up)
            .expect("move portal-c up")
    );

    let after_move = mgr.list_snapshots(Language::En).expect("after move");
    assert_eq!(
        snapshot_ids(&after_move),
        vec!["hssk", "portal-c", "portal-b", "offline-cleaner"]
    );
    assert_eq!(after_move[0].sort_order, Some(0));
    assert_eq!(after_move[1].sort_order, Some(1));
    assert_eq!(after_move[2].sort_order, Some(2));

    assert!(
        mgr.move_in_sidebar("hssk", MoveDirection::Down)
            .expect("move hssk down")
    );
    let after_down = mgr.list_snapshots(Language::En).expect("after down");
    assert_eq!(
        snapshot_ids(&after_down),
        vec!["portal-c", "hssk", "portal-b", "offline-cleaner"]
    );

    // 3. Pinning places tools in the Pinned group at the end of Pinned sort_order.
    mgr.set_pinned("portal-b", true).expect("pin portal-b");
    mgr.set_pinned("hssk", true).expect("pin hssk");
    // Idempotent re-pin does not disturb order.
    mgr.set_pinned("portal-b", true).expect("re-pin portal-b");

    let pinned_snaps = mgr.list_snapshots(Language::En).expect("pinned snaps");
    assert_eq!(
        snapshot_ids(&pinned_snaps),
        vec!["portal-b", "hssk", "portal-c", "offline-cleaner"]
    );
    assert!(pinned_snaps[0].pinned);
    assert_eq!(pinned_snaps[0].sort_order, Some(0));
    assert!(pinned_snaps[1].pinned);
    assert_eq!(pinned_snaps[1].sort_order, Some(1));

    // Reorder within Pinned group.
    assert!(
        mgr.move_in_sidebar("hssk", MoveDirection::Up)
            .expect("move hssk up in pinned")
    );
    let pinned_reordered = mgr.list_snapshots(Language::En).expect("pinned reordered");
    assert_eq!(
        snapshot_ids(&pinned_reordered),
        vec!["hssk", "portal-b", "portal-c", "offline-cleaner"]
    );
    assert_eq!(pinned_reordered[0].sort_order, Some(0));
    assert_eq!(pinned_reordered[1].sort_order, Some(1));

    // 4. Disabling preserves pinned & sort_order, blocks ensure_enabled, and hides from sidebar moves.
    mgr.set_enabled("portal-b", false)
        .expect("disable portal-b");
    assert!(!mgr.is_enabled("portal-b").expect("is_enabled"));
    assert!(matches!(
        mgr.ensure_enabled("portal-b"),
        Err(NexaError::ToolDisabled { tool_id }) if tool_id == "portal-b"
    ));
    let disabled_snap = mgr
        .get_snapshot("portal-b", Language::En)
        .expect("disabled snap");
    assert!(!disabled_snap.enabled);
    assert!(disabled_snap.pinned, "pinned preserved across disable");
    assert_eq!(
        disabled_snap.sort_order,
        Some(1),
        "sort_order preserved across disable"
    );
    assert_eq!(
        mgr.can_move_in_sidebar("portal-b")
            .expect("disabled can_move"),
        (false, false)
    );
    assert!(
        !mgr.move_in_sidebar("portal-b", MoveDirection::Up)
            .expect("disabled move_in_sidebar")
    );

    // Re-enable portal-b and unpin it -> appends to the end of PortalIntegrations (after portal-c).
    mgr.set_enabled("portal-b", true)
        .expect("re-enable portal-b");
    mgr.set_pinned("portal-b", false).expect("unpin portal-b");
    let after_unpin = mgr.list_snapshots(Language::En).expect("after unpin");
    assert_eq!(
        snapshot_ids(&after_unpin),
        vec!["hssk", "portal-c", "portal-b", "offline-cleaner"]
    );

    // 5. RunLock::acquire_for_tool blocks disabling and resetting that tool, without blocking others.
    {
        let _hssk_lock =
            RunLock::acquire_for_tool(&settings, "hssk").expect("acquire hssk run lock");
        assert!(matches!(
            mgr.set_enabled("hssk", false),
            Err(NexaError::AlreadyRunning)
        ));
        assert!(matches!(
            mgr.reset_tool("hssk", ToolResetScope::default_safe()),
            Err(NexaError::AlreadyRunning)
        ));
        // Unrelated tool is unaffected by hssk's per-tool lock.
        mgr.set_enabled("offline-cleaner", false)
            .expect("unrelated tool disable succeeds while hssk locked");
        mgr.set_enabled("offline-cleaner", true)
            .expect("re-enable offline-cleaner");
    }

    // 6. Seed non-destructive and protected state for HSSK + another tool, then reset HSSK (`all`).
    store
        .upsert_catalog("hssk", "exam_types", "[{\"id\":1}]", "2026-12-05T10:00:00Z")
        .expect("hssk catalog 1");
    store
        .upsert_catalog(
            "hssk:health-checkup",
            "wards",
            "[{\"id\":2}]",
            "2026-12-05T10:00:00Z",
        )
        .expect("hssk catalog 2");
    store
        .upsert_catalog("portal-b", "codes", "[{\"id\":9}]", "2026-12-05T10:00:00Z")
        .expect("portal-b catalog");

    store
        .set_kv("hssk", "last_sync", "\"ok\"", "2026-12-05T10:00:00Z")
        .expect("hssk kv 1");
    store
        .set_kv("hssk", "facility_hint", "\"01001\"", "2026-12-05T10:00:00Z")
        .expect("hssk kv 2");
    store
        .set_kv(
            "offline-cleaner",
            "mode",
            "\"upper\"",
            "2026-12-05T10:00:00Z",
        )
        .expect("cleaner kv");

    let mut ui = UiSettings::default();
    ui.set_tool_settings("hssk", &json!({ "last_username": "dr_a" }))
        .expect("set hssk ui settings");
    ui.set_tool_settings("offline-cleaner", &json!({ "uppercase": true }))
        .expect("set cleaner ui settings");
    ui.save(&settings).expect("save ui settings");

    let hssk_vault = ProviderSecretVault::new(&settings, secrets.clone(), "hssk");
    let exp = now_unix_secs() + 3600;
    hssk_vault
        .save_json_secret(
            "token",
            &TokenData::from_token(make_test_jwt(exp), Some(exp)),
        )
        .expect("save hssk token");
    hssk_vault
        .save_metadata(
            "profile",
            &ProfileData {
                display_name: "Clinic".to_string(),
                username: "clinic_user_1234".to_string(),
                healthfacilities_id: Some("01001".to_string()),
                role_type: Some("1".to_string()),
                doctor_id: Some("7".to_string()),
                ..ProfileData::default()
            },
        )
        .expect("save hssk profile");

    // Protected clinical/audit state that reset_tool MUST NEVER delete.
    let hssk_ns = ledger_namespace("hssk", "health-checkup");
    store
        .mark_done(
            &hssk_ns,
            "001090000001|2026-12-05",
            Some("PAT-1"),
            Some("REC-999"),
            1_700_000_000.0,
        )
        .expect("mark_done ledger");
    store
        .record_run(&RunRecord {
            id: "hssk-run-keep".to_string(),
            tool_id: "hssk".to_string(),
            workflow_id: "health-checkup".to_string(),
            kind: "create".to_string(),
            dry_run: false,
            started_at: "2026-12-05T09:00:00".to_string(),
            finished_at: Some("2026-12-05T09:01:00".to_string()),
            duration_ms: 60_000,
            total_rows: 10,
            ok_count: 10,
            failed_count: 0,
            skipped_count: 0,
            aborted: false,
            abort_reason: String::new(),
            run_dir: tmp.path().join("hssk-keep").display().to_string(),
            has_results_xlsx: true,
            has_failed_rows_xlsx: false,
        })
        .expect("record hssk run");
    let mapping_path = settings
        .tool_workflow_config_dir("hssk", "health-checkup")
        .expect("workflow dir")
        .join("mapping.yaml");
    fs::create_dir_all(mapping_path.parent().expect("parent")).expect("mkdir mapping");
    fs::write(&mapping_path, "header_row: 3\n# user custom mapping\n").expect("write mapping");

    let pre_snap = mgr
        .get_snapshot("hssk", Language::En)
        .expect("pre-reset snap");
    assert_eq!(pre_snap.cached_catalog_count, 2);
    assert_eq!(pre_snap.kv_entry_count, 2);
    assert!(pre_snap.pinned);
    assert!(matches!(
        pre_snap.auth_status,
        ToolAuthStatus::Authenticated { .. }
    ));

    let reset_summary = mgr
        .reset_tool("hssk", ToolResetScope::all())
        .expect("reset hssk");
    assert_eq!(reset_summary.tool_id, "hssk");
    assert_eq!(reset_summary.cleared_catalogs, 2);
    assert_eq!(reset_summary.cleared_kv_entries, 2);
    assert!(reset_summary.cleared_ui_settings);
    assert!(reset_summary.preferences_reset);
    assert!(reset_summary.session_cleared);

    // Non-destructive targets are cleared for hssk.
    let post_snap = mgr
        .get_snapshot("hssk", Language::En)
        .expect("post-reset snap");
    assert_eq!(post_snap.cached_catalog_count, 0);
    assert_eq!(post_snap.kv_entry_count, 0);
    assert!(!post_snap.pinned);
    assert_eq!(post_snap.sort_order, None);
    assert_eq!(post_snap.auth_status, ToolAuthStatus::SignedOut);

    let reloaded_ui = UiSettings::load(&settings).expect("reload ui settings");
    assert!(!reloaded_ui.tool_settings.contains_key("hssk"));
    assert!(reloaded_ui.tool_settings.contains_key("offline-cleaner"));

    // Protected state for hssk MUST survive untouched.
    assert_eq!(
        store
            .get_state(&hssk_ns, "001090000001|2026-12-05")
            .expect("ledger state"),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store
            .lookup_record_id(&hssk_ns, "001090000001|2026-12-05")
            .expect("ledger record_id"),
        Some("REC-999".to_string())
    );
    let hssk_runs = runtime
        .history()
        .list_runs(&RunFilter {
            tool_id: Some("hssk".to_string()),
            ..Default::default()
        })
        .expect("hssk runs");
    assert_eq!(hssk_runs.len(), 1);
    assert_eq!(hssk_runs[0].id, "hssk-run-keep");
    assert_eq!(
        fs::read_to_string(&mapping_path).expect("mapping preserved"),
        "header_row: 3\n# user custom mapping\n"
    );

    // Other tools' catalogs and KV entries remain untouched.
    assert_eq!(
        store
            .count_catalogs_for_tool("portal-b")
            .expect("portal-b catalogs"),
        1
    );
    assert_eq!(
        store.count_tool_kv("offline-cleaner").expect("cleaner kv"),
        1
    );
}

// ── Test 4: Mock standalone offline utility with NoopTransport + BatchRunner + tool_kv + UiSettings ──

#[tokio::test]
async fn mock_standalone_offline_utility_runs_with_noop_transport_without_hssk_credentials() {
    let tmp = TempDir::new().expect("tempdir");
    let settings = test_settings(&tmp);
    let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
    let secrets: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());

    let mut registry = ToolRegistry::with_builtin_tools();
    let offline_tool = Arc::new(MockOfflineTool::new(
        "offline-cleaner",
        "clean",
        ToolCategory::LocalUtilities,
        "Offline Cleaner",
    ));
    registry.register(offline_tool.clone());

    let runtime = AppRuntime::with_backends_and_registry(
        settings.clone(),
        store.clone(),
        secrets,
        HsskConfig::default(),
        registry,
    );

    // Zero HSSK credentials present.
    assert_eq!(
        HsskTool::new().auth_status(runtime.context()),
        ToolAuthStatus::SignedOut
    );
    assert_eq!(
        offline_tool.auth_status(runtime.context()),
        ToolAuthStatus::NotRequired
    );

    let input_path = tmp.path().join("offline_input.xlsx");
    write_simple_workbook(
        &input_path,
        &[("ROW-1", "  alpha  "), ("ROW-2", "  beta  ")],
    );

    let mapping = simple_mapping();
    let schema = SimpleSchema("clean");
    let cancel = CancellationToken::new();

    // Dry-run via BatchRunner + NoopTransport.
    let dry_opts = RunOptions {
        input_path: input_path.clone(),
        mapping: mapping.clone(),
        mode: ExecutionMode::DryRun,
        limit: None,
        settings: settings.clone(),
        throttle: fast_throttle(),
        retry_pending: false,
        reset_ledger: false,
        cancel: cancel.clone(),
        token_exp_unix: None,
    };
    let mut dry_op = OfflineCleanOp::new();
    let mut transport = NoopTransport;
    let dry_out = BatchRunner::run(
        &mut dry_op,
        &schema,
        &mut transport,
        store.as_ref(),
        &dry_opts,
        &Callbacks::default(),
    )
    .await
    .expect("offline dry-run");
    assert_eq!(dry_out.tool_id, "offline-cleaner");
    assert_eq!(dry_out.workflow_id, "clean");
    assert_eq!(dry_out.summary.count(RowStatus::DryRunOk), 2);
    assert!(dry_op.processed.is_empty());

    // Live run via BatchRunner + NoopTransport (zero network).
    let live_opts = RunOptions {
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        ..dry_opts
    };
    let mut live_op = OfflineCleanOp::new();
    let live_out = BatchRunner::run(
        &mut live_op,
        &schema,
        &mut transport,
        store.as_ref(),
        &live_opts,
        &Callbacks::default(),
    )
    .await
    .expect("offline live run");
    assert_eq!(live_out.summary.created(), 2);
    assert_eq!(
        live_op.processed,
        vec![
            ("ROW-1".to_string(), "ALPHA".to_string()),
            ("ROW-2".to_string(), "BETA".to_string()),
        ]
    );
    assert!(live_out.has_results_xlsx);

    // Ledger entries are namespaced to "offline-cleaner:clean", never colliding with HSSK.
    let offline_ns = ledger_namespace("offline-cleaner", "clean");
    assert_eq!(
        store
            .lookup_record_id(&offline_ns, "ROW-1")
            .expect("lookup"),
        Some("CLEAN-ROW-1".to_string())
    );
    assert_eq!(
        store
            .lookup_record_id(&ledger_namespace("hssk", "health-checkup"), "ROW-1")
            .expect("hssk lookup"),
        None
    );

    // Re-running skips already-processed rows via the offline ledger.
    let mut rerun_op = OfflineCleanOp::new();
    let rerun_out = BatchRunner::run(
        &mut rerun_op,
        &schema,
        &mut transport,
        store.as_ref(),
        &live_opts,
        &Callbacks::default(),
    )
    .await
    .expect("offline rerun");
    assert_eq!(rerun_out.summary.skipped_count(), 2);
    assert!(rerun_op.processed.is_empty());

    // Tool-specific KV and UiSettings::tool_settings round-trip cleanly.
    store
        .set_kv(
            "offline-cleaner",
            "last_preset",
            "\"trim_upper\"",
            "2026-12-05T12:00:00Z",
        )
        .expect("set kv");
    assert_eq!(
        store
            .get_kv("offline-cleaner", "last_preset")
            .expect("get kv")
            .map(|e| e.value_json),
        Some("\"trim_upper\"".to_string())
    );

    let mut ui = UiSettings::load(&settings).expect("load ui");
    let prefs = MockCleanerPrefs {
        uppercase: true,
        trim_whitespace: true,
    };
    ui.set_tool_settings("offline-cleaner", &prefs)
        .expect("set tool_settings");
    ui.save(&settings).expect("save ui");
    let reloaded = UiSettings::load(&settings).expect("reload ui");
    assert_eq!(
        reloaded.get_tool_settings::<MockCleanerPrefs>("offline-cleaner"),
        prefs
    );

    // Run history recorded strictly under offline-cleaner (3 runs), 0 for hssk.
    assert_eq!(
        runtime
            .history()
            .list_runs(&RunFilter {
                tool_id: Some("offline-cleaner".to_string()),
                ..Default::default()
            })
            .expect("offline runs")
            .len(),
        3
    );
    assert!(
        runtime
            .history()
            .list_runs(&RunFilter {
                tool_id: Some("hssk".to_string()),
                ..Default::default()
            })
            .expect("hssk runs")
            .is_empty()
    );
}

// ── Test 5: Mock second external portal with ProviderSecretVault + ThrottledApiClient + wiremock ──

#[tokio::test]
async fn mock_second_external_portal_is_completely_isolated_from_hssk() {
    let tmp = TempDir::new().expect("tempdir");
    let settings = test_settings(&tmp);
    let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
    let secrets = Arc::new(InMemorySecretStore::new());

    let mock_portal = Arc::new(MockPortalTool::new(
        "mock-portal",
        "mock-portal",
        "mock-portal",
        "Mock Portal",
    ));
    let mut registry = ToolRegistry::with_builtin_tools();
    registry.register(mock_portal.clone());

    let runtime = AppRuntime::with_backends_and_registry(
        settings.clone(),
        store.clone(),
        secrets.clone(),
        HsskConfig::default(),
        registry,
    );

    // 1. Seed distinct provider tokens in shared SecretStore under separate provider namespaces.
    let exp = now_unix_secs() + 3600;
    let hssk_jwt = make_test_jwt(exp);
    let portal_jwt = make_test_jwt(exp + 600);
    assert_ne!(hssk_jwt, portal_jwt);

    let hssk_vault = ProviderSecretVault::new(&settings, secrets.clone(), "hssk");
    hssk_vault
        .save_json_secret("token", &TokenData::from_token(hssk_jwt.clone(), Some(exp)))
        .expect("save hssk token");
    let portal_vault = ProviderSecretVault::new(&settings, secrets.clone(), "mock-portal");
    portal_vault
        .save_json_secret(
            "token",
            &TokenData::from_token(portal_jwt.clone(), Some(exp + 600)),
        )
        .expect("save portal token");

    assert!(matches!(
        HsskTool::new().auth_status(runtime.context()),
        ToolAuthStatus::Authenticated { .. }
    ));
    assert!(matches!(
        mock_portal.auth_status(runtime.context()),
        ToolAuthStatus::Authenticated { .. }
    ));

    // 2. Seed HSSK SQLite state (ledger, catalog_cache, tool_kv, runs, tool_settings) to prove
    //    nothing in mock-portal's execution or reset interferes with HSSK.
    let hssk_ns = ledger_namespace("hssk", "health-checkup");
    store
        .mark_done(
            &hssk_ns,
            "SHARED-KEY-1",
            Some("HPAT-1"),
            Some("HREC-1"),
            1.0,
        )
        .expect("hssk ledger");
    store
        .upsert_catalog("hssk", "exam_types", "[{\"id\":1}]", "2026-12-05T10:00:00Z")
        .expect("hssk catalog");
    store
        .set_kv("hssk", "pref", "\"hssk_val\"", "2026-12-05T10:00:00Z")
        .expect("hssk kv");

    store
        .upsert_catalog(
            "mock-portal",
            "item_types",
            "[{\"id\":99}]",
            "2026-12-05T10:00:00Z",
        )
        .expect("portal catalog");
    store
        .set_kv(
            "mock-portal",
            "pref",
            "\"portal_val\"",
            "2026-12-05T10:00:00Z",
        )
        .expect("portal kv");

    let mut ui = UiSettings::default();
    ui.set_tool_settings("hssk", &json!({ "last_module_id": "health-checkup" }))
        .expect("hssk ui");
    ui.set_tool_settings("mock-portal", &json!({ "env": "staging" }))
        .expect("portal ui");
    ui.save(&settings).expect("save ui");

    // 3. Spin up wiremock expecting ONLY mock-portal's Bearer token, and run BatchRunner while
    //    holding HSSK's RunLock to prove independent per-tool locking.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/items"))
        .and(header(
            "authorization",
            format!("Bearer {portal_jwt}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "MP-REC-1" })))
        .expect(1)
        .mount(&server)
        .await;

    let input_path = tmp.path().join("portal_input.xlsx");
    // Deliberately reuse the SAME dedup key ("SHARED-KEY-1") as HSSK to prove ledger namespace isolation.
    write_simple_workbook(&input_path, &[("SHARED-KEY-1", "payload-for-portal")]);

    let _hssk_lock = RunLock::acquire_for_tool(&settings, "hssk").expect("acquire hssk lock");

    let cancel = CancellationToken::new();
    let loaded_portal_token = portal_vault
        .load_json_secret::<TokenData>("token")
        .expect("load portal token");
    let mut client = ThrottledApiClient::new(
        server.uri(),
        Default::default(),
        fast_throttle(),
        cancel.clone(),
        None,
    )
    .expect("create ThrottledApiClient")
    .with_bearer_token(&loaded_portal_token.token)
    .expect("set bearer token");

    let run_opts = RunOptions {
        input_path,
        mapping: simple_mapping(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings: settings.clone(),
        throttle: fast_throttle(),
        retry_pending: false,
        reset_ledger: false,
        cancel,
        token_exp_unix: loaded_portal_token.exp,
    };

    let mut op = MockPortalSubmitOp;
    let schema = SimpleSchema("submit");
    let out = BatchRunner::run(
        &mut op,
        &schema,
        &mut client,
        store.as_ref(),
        &run_opts,
        &Callbacks::default(),
    )
    .await
    .expect("mock-portal batch succeeds even while hssk RunLock is held");

    assert_eq!(out.tool_id, "mock-portal");
    assert_eq!(out.workflow_id, "submit");
    assert_eq!(out.summary.created(), 1);

    // Same dedup key resolves independently per ledger namespace.
    let portal_ns = ledger_namespace("mock-portal", "submit");
    assert_eq!(
        store
            .lookup_record_id(&portal_ns, "SHARED-KEY-1")
            .expect("portal ledger"),
        Some("MP-REC-1".to_string())
    );
    assert_eq!(
        store
            .lookup_record_id(&hssk_ns, "SHARED-KEY-1")
            .expect("hssk ledger"),
        Some("HREC-1".to_string())
    );

    // 4. Reset mock-portal (including session) -> leaves HSSK completely untouched, and preserves
    //    mock-portal's own ledger & run history.
    let summary = runtime
        .tool_manager()
        .reset_tool("mock-portal", ToolResetScope::all())
        .expect("reset mock-portal");
    assert_eq!(summary.cleared_catalogs, 1);
    assert_eq!(summary.cleared_kv_entries, 1);
    assert!(summary.cleared_ui_settings);
    assert!(summary.session_cleared);

    // mock-portal session/cache/kv/settings cleared; its ledger & runs preserved.
    assert_eq!(
        mock_portal.auth_status(runtime.context()),
        ToolAuthStatus::SignedOut
    );
    assert_eq!(
        store
            .count_catalogs_for_tool("mock-portal")
            .expect("portal cat"),
        0
    );
    assert_eq!(store.count_tool_kv("mock-portal").expect("portal kv"), 0);
    assert_eq!(
        store
            .lookup_record_id(&portal_ns, "SHARED-KEY-1")
            .expect("portal ledger preserved"),
        Some("MP-REC-1".to_string())
    );
    assert_eq!(
        runtime
            .history()
            .list_runs(&RunFilter {
                tool_id: Some("mock-portal".to_string()),
                ..Default::default()
            })
            .expect("portal runs preserved")
            .len(),
        1
    );

    // HSSK secrets, catalogs, KV, UiSettings, and ledger are 100% untouched.
    assert!(matches!(
        HsskTool::new().auth_status(runtime.context()),
        ToolAuthStatus::Authenticated { .. }
    ));
    assert_eq!(
        hssk_vault
            .load_json_secret::<TokenData>("token")
            .map(|t| t.token),
        Some(hssk_jwt)
    );
    assert_eq!(store.count_catalogs_for_tool("hssk").expect("hssk cat"), 1);
    assert_eq!(store.count_tool_kv("hssk").expect("hssk kv"), 1);
    assert_eq!(
        store
            .lookup_record_id(&hssk_ns, "SHARED-KEY-1")
            .expect("hssk ledger intact"),
        Some("HREC-1".to_string())
    );
    let ui_after = UiSettings::load(&settings).expect("reload ui");
    assert!(ui_after.tool_settings.contains_key("hssk"));
    assert!(!ui_after.tool_settings.contains_key("mock-portal"));
}

// ── Test 6: Same-second multi-tool runs do not collide on run_id ──

#[tokio::test]
async fn same_second_multi_tool_runs_both_exist_in_runs_without_collision() {
    let tmp = TempDir::new().expect("tempdir");
    let settings = test_settings(&tmp);
    let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
    let secrets: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());

    let mut registry = ToolRegistry::with_builtin_tools();
    registry.register(Arc::new(MockOfflineTool::new(
        "offline-cleaner",
        "clean",
        ToolCategory::LocalUtilities,
        "Offline Cleaner",
    )));
    registry.register(Arc::new(MockPortalTool::new(
        "mock-portal",
        "mock-portal",
        "submit",
        "Mock Portal",
    )));
    let runtime = AppRuntime::with_backends_and_registry(
        settings.clone(),
        store.clone(),
        secrets,
        HsskConfig::default(),
        registry,
    );

    let input_path = tmp.path().join("shared_input.xlsx");
    write_simple_workbook(&input_path, &[("KEY-1", "payload")]);
    let opts = RunOptions {
        input_path,
        mapping: simple_mapping(),
        mode: ExecutionMode::DryRun,
        limit: None,
        settings,
        throttle: fast_throttle(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let mut op1 = OfflineCleanOp::new();
    let mut op2 = MockPortalSubmitOp;
    let schema1 = SimpleSchema("clean");
    let schema2 = SimpleSchema("submit");
    let mut t1 = NoopTransport;
    let mut t2 = NoopTransport;

    let callbacks = Callbacks::default();

    let (out1, out2) = tokio::join!(
        BatchRunner::run(
            &mut op1,
            &schema1,
            &mut t1,
            store.as_ref(),
            &opts,
            &callbacks,
        ),
        BatchRunner::run(
            &mut op2,
            &schema2,
            &mut t2,
            store.as_ref(),
            &opts,
            &callbacks,
        ),
    );
    let out1 = out1.expect("offline-cleaner dry-run");
    let out2 = out2.expect("mock-portal dry-run");

    assert!(out1.run_id.starts_with("offline-cleaner-run-"));
    assert!(out2.run_id.starts_with("mock-portal-run-"));
    assert_ne!(out1.run_id, out2.run_id);

    let all_runs = runtime
        .history()
        .list_runs(&RunFilter::default())
        .expect("list runs");
    assert_eq!(all_runs.len(), 2);
    let ids: HashSet<&str> = all_runs.iter().map(|r| r.id.as_str()).collect();
    assert!(ids.contains(out1.run_id.as_str()));
    assert!(ids.contains(out2.run_id.as_str()));
}
