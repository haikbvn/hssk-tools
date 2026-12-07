use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Value, json};
use tempfile::tempdir;

use nexa_batch::export_runner::{
    ExportCallbacks, ExportEta, ExportItem, ExportJob, ExportOptions, ExportPage, ExportProgress,
    ExportRunner, requires_detail_fetch,
};
use nexa_batch::lock::RunLock;
use nexa_batch::mode::{ExecutionMode, LiveConfirmation};
use nexa_batch::operation::{
    BatchMode, BatchOperation, CoercedRow, NoopTransport, PreparedRow, SendOutcome,
};
use nexa_batch::runner::{
    BatchRunner, Callbacks, RowResult, RunOptions, estimate_batch_seconds,
    sanitize_artifact_relpath, token_expiry_warning_from_exp,
};
use nexa_platform::CancellationToken;
use nexa_platform::api::transport::{ApiTransport, DynTransport};
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::{Language, MessageCode, Msg, RowStatus};
use nexa_platform::http::HttpThrottleConfig;
use nexa_platform::storage::{
    LedgerState, PENDING_ERR_CANCELLED, PENDING_ERR_UNCERTAIN_5XX, RunFilter, SqliteStore,
    StateStore, ledger_namespace,
};
use nexa_tabular::excel::export_writer::ExportFormat;
use nexa_tabular::excel::failed_rows::{ERROR_COLUMN_HEADER, FAILED_ROWS_FILENAME};
use nexa_tabular::excel::reader::{self, RawRow};
use nexa_tabular::mapping::{
    ColumnSpec, ColumnType, ComputedSpec, DefaultsSpec, IdentifierSpec, MappingConfig, SearchSpec,
};
use nexa_tabular::schema::{
    ExampleVal, ExportSource, FieldDefault, FieldGroup, FieldKind, FieldMeta, FieldSection,
    RecordSchema, field_by_id_from_fields, patient_detail_targets_from_fields,
    record_info_targets_from_fields, validate_payload_against_schema,
};

// ---------------------------------------------------------------------------
// Shared test schema, mapping, transport, and operation mocks
// ---------------------------------------------------------------------------

static MOCK_FIELDS: [FieldMeta; 4] = [
    FieldMeta {
        id: "medicalRecordInfo.medicalIdentifierCode",
        api_path: "medicalIdentifierCode",
        section: FieldSection::Identifier,
        group: FieldGroup::PatientId,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Mã định danh",
        label_en: "Identifier",
        hint_vi: "",
        range_label_vi: "",
        examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
    },
    FieldMeta {
        id: "medicalRecordInfo.examinationDate",
        api_path: "examinationDate",
        section: FieldSection::RecordInfo,
        group: FieldGroup::VisitInfo,
        kind: FieldKind::Date,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Ngày khám",
        label_en: "Exam Date",
        hint_vi: "",
        range_label_vi: "",
        examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
    },
    FieldMeta {
        id: "patientDetail.pulse",
        api_path: "pulse",
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Integer,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: Some((30.0, 220.0)),
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Mạch",
        label_en: "Pulse",
        hint_vi: "",
        range_label_vi: "30-220",
        examples: [ExampleVal::int(75), ExampleVal::EMPTY],
    },
    FieldMeta {
        id: "patientDetail.note",
        api_path: "note",
        section: FieldSection::PatientDetail,
        group: FieldGroup::Diagnosis,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Ghi chú",
        label_en: "Note",
        hint_vi: "",
        range_label_vi: "",
        examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
    },
];

struct MockSchema;

impl RecordSchema for MockSchema {
    fn module_id(&self) -> &'static str {
        "mock-clinical"
    }

    fn fields(&self) -> &'static [FieldMeta] {
        &MOCK_FIELDS
    }

    fn record_info_targets(&self) -> HashSet<&'static str> {
        record_info_targets_from_fields(&MOCK_FIELDS)
    }

    fn patient_detail_targets(&self) -> HashSet<&'static str> {
        patient_detail_targets_from_fields(&MOCK_FIELDS)
    }

    fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
        field_by_id_from_fields(&MOCK_FIELDS, id)
    }

    fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
        validate_payload_against_schema(self, payload)
    }
}

fn mock_mapping() -> MappingConfig {
    let mut columns = IndexMap::new();
    columns.insert(
        "Mã định danh".to_string(),
        ColumnSpec {
            target: "medicalIdentifierCode".to_string(),
            col_type: ColumnType::Str,
            required: true,
            out_format: "%d/%m/%Y %H:%M:%S".to_string(),
            default_time: None,
            options: Vec::new(),
            strict: None,
        },
    );
    columns.insert(
        "Ngày khám".to_string(),
        ColumnSpec {
            target: "examinationDate".to_string(),
            col_type: ColumnType::Datetime,
            required: true,
            out_format: "%d/%m/%Y %H:%M:%S".to_string(),
            default_time: Some("08:00:00".to_string()),
            options: Vec::new(),
            strict: None,
        },
    );
    columns.insert(
        "Mạch".to_string(),
        ColumnSpec {
            target: "pulse".to_string(),
            col_type: ColumnType::Int,
            required: false,
            out_format: "%d/%m/%Y %H:%M:%S".to_string(),
            default_time: None,
            options: Vec::new(),
            strict: None,
        },
    );

    MappingConfig {
        sheet: None,
        header_row: 1,
        identifier: IdentifierSpec {
            column: "Mã định danh".to_string(),
        },
        columns,
        computed: ComputedSpec::default(),
        search: SearchSpec::default(),
        defaults: DefaultsSpec::default(),
    }
}

fn write_test_xlsx(path: &Path, rows: &[(&str, &str, Option<&str>)]) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.write_string(0, 0, "Mã định danh").unwrap();
    ws.write_string(0, 1, "Ngày khám").unwrap();
    ws.write_string(0, 2, "Mạch").unwrap();
    for (idx, (id, date, pulse)) in rows.iter().enumerate() {
        let r = (idx + 1) as u32;
        if !id.is_empty() {
            ws.write_string(r, 0, *id).unwrap();
        }
        if !date.is_empty() {
            ws.write_string(r, 1, *date).unwrap();
        }
        if let Some(p) = pulse {
            ws.write_string(r, 2, *p).unwrap();
        }
    }
    wb.save(path).unwrap();
}

#[derive(Default)]
struct MockTransport {
    calls: Vec<String>,
    cancelled: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl ApiTransport for MockTransport {
    async fn get_json(
        &mut self,
        path: &str,
        _query: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.calls.push(format!("GET {path}"));
        Ok(json!({ "ok": true }))
    }

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        self.calls.push(format!("POST {path}"));
        Ok(json!({ "echo": body, "recordId": 9001 }))
    }

    async fn put_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        self.calls.push(format!("PUT {path}"));
        Ok(json!({ "echo": body }))
    }

    async fn delete_json(&mut self, path: &str) -> Result<Value, NexaError> {
        self.calls.push(format!("DELETE {path}"));
        Ok(json!({ "deleted": true }))
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[derive(Clone)]
enum MockBehavior {
    Normal,
    FailPrepareForId { id: String },
    PatientNotFoundForId { id: String },
    FailSendForId { id: String },
    UncertainSendForId { id: String },
    CancelSendForId { id: String },
    RateLimitedSendForId { id: String },
    AuthExpiredPrepareForId { id: String },
}

struct MockBatchOp {
    mode: BatchMode,
    uses_ledger: bool,
    prepare_calls: Arc<AtomicUsize>,
    send_calls: Arc<AtomicUsize>,
    behavior: MockBehavior,
    next_record_id: i64,
}

impl MockBatchOp {
    fn new(mode: BatchMode, uses_ledger: bool) -> Self {
        Self {
            mode,
            uses_ledger,
            prepare_calls: Arc::new(AtomicUsize::new(0)),
            send_calls: Arc::new(AtomicUsize::new(0)),
            behavior: MockBehavior::Normal,
            next_record_id: 7000,
        }
    }

    fn dedup_key_from_coerced(&self, row: &CoercedRow) -> String {
        let id = row.identifier();
        let dt = row
            .raw
            .get("Ngày khám")
            .map(|c| c.to_raw_string())
            .filter(|s| !s.trim().is_empty());
        nexa_tabular::excel::reader::make_dedup_key(id.as_deref(), dt.as_deref())
    }
}

#[async_trait::async_trait]
impl BatchOperation for MockBatchOp {
    fn tool_id(&self) -> &'static str {
        "mock-tool"
    }

    fn workflow_id(&self) -> &'static str {
        "mock-clinical"
    }

    fn mode(&self) -> BatchMode {
        self.mode
    }

    fn uses_ledger(&self) -> bool {
        self.uses_ledger
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        row.dedup_key_for("Mã định danh", Some("Ngày khám"))
    }

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        transport: DynTransport<'_>,
    ) -> Result<PreparedRow, NexaError> {
        self.prepare_calls.fetch_add(1, Ordering::SeqCst);
        let ident = row.identifier().unwrap_or_default();

        match &self.behavior {
            MockBehavior::FailPrepareForId { id } if id == &ident => {
                return Err(NexaError::ApiError {
                    message: "simulated prepare error".to_string(),
                    status: Some(500),
                    body: None,
                });
            }
            MockBehavior::PatientNotFoundForId { id } if id == &ident => {
                return Err(NexaError::PatientNotFound {
                    message: format!("no patient found for {ident}"),
                    msg: Some(Msg::new(MessageCode::RowNoPatient).with("query", ident)),
                });
            }
            MockBehavior::AuthExpiredPrepareForId { id } if id == &ident => {
                return Err(NexaError::AuthExpired(
                    "token expired mid-batch".to_string(),
                ));
            }
            _ => {}
        }

        // Simulate a lookup GET through DynTransport
        let _ = transport
            .get_json("/mock/patient", &[("q", ident.clone())])
            .await?;

        let payload = json!({
            "medicalIdentifierCode": ident,
            "examinationDate": row.values.get("examinationDate").cloned().unwrap_or(Value::Null),
            "pulse": row.values.get("pulse").cloned().unwrap_or(Value::Null),
        });

        Ok(PreparedRow::ready(
            row.row_index,
            Some(ident.clone()),
            self.dedup_key_from_coerced(row),
            payload,
        )
        .with_patient_id(Some(json!(1000 + row.row_index as i64)))
        .with_who(format!("Patient {ident}")))
    }

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        transport: DynTransport<'_>,
    ) -> Result<SendOutcome, NexaError> {
        self.send_calls.fetch_add(1, Ordering::SeqCst);
        let ident = prepared.identifier.as_deref().unwrap_or("");

        match &self.behavior {
            MockBehavior::FailSendForId { id } if id == ident => {
                return Err(NexaError::ApiError {
                    message: "simulated interrupted send".to_string(),
                    status: Some(502),
                    body: None,
                });
            }
            MockBehavior::UncertainSendForId { id } if id == ident => {
                return Err(NexaError::UncertainOutcome {
                    message: "HTTP 502".to_string(),
                    msg: Some(Msg::new(MessageCode::RowUncertainOutcome).with_detail("HTTP 502")),
                });
            }
            MockBehavior::CancelSendForId { id } if id == ident => {
                return Err(NexaError::BatchCancelled);
            }
            MockBehavior::RateLimitedSendForId { id } if id == ident => {
                return Err(NexaError::RateLimited(
                    "429 rate limited mid-batch".to_string(),
                ));
            }
            _ => {}
        }

        let resp = transport
            .post_json("/mock/create", &prepared.payload)
            .await?;
        let rid = self.next_record_id;
        self.next_record_id += 1;

        let mut outcome = SendOutcome::new(Some(json!(rid)));
        outcome.detail = Some(resp);
        Ok(outcome)
    }
}

fn read_mapping_for_headers(headers: &[&str], id_col: &str) -> MappingConfig {
    let mut columns = IndexMap::new();
    for h in headers {
        columns.insert(
            (*h).to_string(),
            ColumnSpec {
                target: (*h).to_string(),
                col_type: ColumnType::Str,
                required: *h == id_col,
                out_format: "%d/%m/%Y %H:%M:%S".to_string(),
                default_time: None,
                options: Vec::new(),
                strict: None,
            },
        );
    }
    MappingConfig {
        sheet: None,
        header_row: 1,
        identifier: IdentifierSpec {
            column: id_col.to_string(),
        },
        columns,
        computed: ComputedSpec::default(),
        search: SearchSpec::default(),
        defaults: DefaultsSpec::default(),
    }
}

// ---------------------------------------------------------------------------
// 1. ExecutionMode::DryRun vs Live(LiveConfirmation)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn dry_run_writes_payload_json_and_never_executes_send_or_writes_ledger() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("input.xlsx");
    write_test_xlsx(
        &xlsx,
        &[
            ("001234567890", "17/06/2026", Some("78")),
            ("001234567891", "18/06/2026", Some("82")),
        ],
    );

    let store = SqliteStore::open_in_memory().unwrap();
    let schema = MockSchema;
    let mapping = mock_mapping();
    let mut transport = MockTransport::default();
    let mut op = MockBatchOp::new(BatchMode::Create, true);
    let ns = ledger_namespace("mock-tool", "mock-clinical");

    let opts = RunOptions {
        input_path: xlsx.clone(),
        mapping: mapping.clone(),
        mode: ExecutionMode::DryRun,
        limit: None,
        settings: settings.clone(),
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let outcome = BatchRunner::run(
        &mut op,
        &schema,
        &mut transport,
        &store,
        &opts,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert!(outcome.dry_run);
    assert_eq!(outcome.tool_id, "mock-tool");
    assert_eq!(outcome.workflow_id, "mock-clinical");
    assert_eq!(outcome.summary.ok_count(), 2);
    assert_eq!(outcome.summary.failed_count(), 0);
    assert_eq!(outcome.summary.count(RowStatus::DryRunOk), 2);
    assert_eq!(op.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        op.send_calls.load(Ordering::SeqCst),
        0,
        "dry-run must NEVER call execute_send"
    );
    assert!(
        outcome
            .run_dir
            .starts_with(settings.tool_output_dir("mock-tool").unwrap()),
        "run_dir must be nested under <output_dir>/<tool_id>/"
    );

    // Payload files written for each prepared row
    let p2 = outcome.run_dir.join("payloads/row_2.json");
    let p3 = outcome.run_dir.join("payloads/row_3.json");
    assert!(p2.exists());
    assert!(p3.exists());
    let payload2: Value = serde_json::from_str(&fs::read_to_string(p2).unwrap()).unwrap();
    assert_eq!(payload2["medicalIdentifierCode"], json!("001234567890"));
    assert_eq!(payload2["pulse"], json!(78));

    // Ledger must remain completely untouched in DryRun
    assert!(!store.has_pending(&ns).unwrap());
    assert_eq!(
        store.get_state(&ns, "001234567890|17/06/2026").unwrap(),
        None
    );

    // Run history IS recorded with dry_run = true and failed_rows.xlsx absent
    assert!(outcome.has_results_xlsx);
    assert!(!outcome.has_failed_rows_xlsx);
    assert!(!outcome.run_dir.join(FAILED_ROWS_FILENAME).exists());

    // Now run in Live(LiveConfirmation::from_cli_commit_confirmed()) -> calls execute_send & marks done
    let live_opts = RunOptions {
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        ..opts
    };
    let live_outcome = BatchRunner::run(
        &mut op,
        &schema,
        &mut transport,
        &store,
        &live_opts,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert!(!live_outcome.dry_run);
    assert_eq!(live_outcome.summary.created(), 2);
    assert_eq!(op.send_calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        store.get_state(&ns, "001234567890|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store
            .lookup_record_id(&ns, "001234567890|17/06/2026")
            .unwrap(),
        Some("7000".to_string())
    );
}

// ---------------------------------------------------------------------------
// 2. Write-ahead `pending` crash recovery
// ---------------------------------------------------------------------------

#[tokio::test]
async fn write_ahead_pending_flags_interrupted_rows_until_retry_pending() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("recovery.xlsx");
    write_test_xlsx(
        &xlsx,
        &[
            ("ID_OK", "17/06/2026", Some("70")),
            ("ID_CRASH", "17/06/2026", Some("72")),
        ],
    );

    let store = SqliteStore::open_in_memory().unwrap();
    let schema = MockSchema;
    let mapping = mock_mapping();
    let mut transport = MockTransport::default();
    let ns = ledger_namespace("mock-tool", "mock-clinical");

    // Run 1: ID_OK succeeds; ID_CRASH is interrupted during execute_send -> remains pending!
    let mut op1 = MockBatchOp::new(BatchMode::Create, true);
    op1.behavior = MockBehavior::FailSendForId {
        id: "ID_CRASH".to_string(),
    };
    let opts1 = RunOptions {
        input_path: xlsx.clone(),
        mapping: mapping.clone(),
        mode: ExecutionMode::Live(LiveConfirmation::from_gui_modal_confirmed()),
        limit: None,
        settings: settings.clone(),
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let run1 = BatchRunner::run(
        &mut op1,
        &schema,
        &mut transport,
        &store,
        &opts1,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert_eq!(run1.summary.created(), 1);
    assert_eq!(run1.summary.count(RowStatus::Failed), 1);
    assert_eq!(
        store.get_state(&ns, "ID_OK|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store.get_state(&ns, "ID_CRASH|17/06/2026").unwrap(),
        Some(LedgerState::Pending)
    );
    assert!(store.has_pending(&ns).unwrap());

    // Run 2 without retry_pending: ID_OK is SkippedAlready, ID_CRASH is PendingVerify (0 sends!)
    let mut op2 = MockBatchOp::new(BatchMode::Create, true);
    let run2 = BatchRunner::run(
        &mut op2,
        &schema,
        &mut transport,
        &store,
        &opts1,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert_eq!(run2.summary.skipped_count(), 1);
    assert_eq!(run2.summary.count(RowStatus::PendingVerify), 1);
    assert_eq!(run2.summary.failed_count(), 1);
    assert_eq!(op2.send_calls.load(Ordering::SeqCst), 0);
    assert!(run2.has_failed_rows_xlsx);

    // Run 3 with retry_pending = true: ID_OK still skipped, ID_CRASH retried & marked done!
    let mut op3 = MockBatchOp::new(BatchMode::Create, true);
    let opts3 = RunOptions {
        retry_pending: true,
        ..opts1
    };
    let run3 = BatchRunner::run(
        &mut op3,
        &schema,
        &mut transport,
        &store,
        &opts3,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert_eq!(run3.summary.skipped_count(), 1);
    assert_eq!(run3.summary.created(), 1);
    assert_eq!(run3.summary.failed_count(), 0);
    assert_eq!(op3.send_calls.load(Ordering::SeqCst), 1);
    assert!(!store.has_pending(&ns).unwrap());
    assert_eq!(
        store.get_state(&ns, "ID_CRASH|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert!(!run3.has_failed_rows_xlsx);
}

#[tokio::test]
async fn write_ahead_pending_survives_batch_cancelled_during_send() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("abort.xlsx");
    write_test_xlsx(&xlsx, &[("ID_ABORT", "17/06/2026", Some("75"))]);

    let store = SqliteStore::open_in_memory().unwrap();
    let schema = MockSchema;
    let mapping = mock_mapping();
    let mut transport = MockTransport::default();
    let ns = ledger_namespace("mock-tool", "mock-clinical");
    let mut op = MockBatchOp::new(BatchMode::Create, true);
    op.behavior = MockBehavior::CancelSendForId {
        id: "ID_ABORT".to_string(),
    };

    let opts = RunOptions {
        input_path: xlsx,
        mapping,
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let outcome = BatchRunner::run(
        &mut op,
        &schema,
        &mut transport,
        &store,
        &opts,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert!(outcome.summary.aborted);
    assert_eq!(
        store.get_state(&ns, "ID_ABORT|17/06/2026").unwrap(),
        Some(LedgerState::Pending)
    );
    let pending = store.list_pending(&ns).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].last_run_id.as_deref(),
        Some(outcome.run_id.as_str())
    );
    assert_eq!(
        pending[0].last_error_code.as_deref(),
        Some(PENDING_ERR_CANCELLED)
    );
}

// ---------------------------------------------------------------------------
// 3. BatchRunner end-to-end reports & RunRecord SQLite insert
// ---------------------------------------------------------------------------

#[tokio::test]
async fn batch_runner_e2e_reports_failed_rows_xlsx_and_run_record() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("mixed.xlsx");
    write_test_xlsx(
        &xlsx,
        &[
            ("PAT_OK", "17/06/2026", Some("76")),
            ("", "17/06/2026", Some("80")), // Invalid: blank required identifier
            ("PAT_MISSING", "17/06/2026", Some("88")), // NoPatient from prepare_row
            ("PAT_OK_2", "18/06/2026", Some("250")), // Created + soft-range warning
        ],
    );

    let store = SqliteStore::open_in_memory().unwrap();
    let schema = MockSchema;
    let mapping = mock_mapping();
    let mut transport = MockTransport::default();
    let mut op = MockBatchOp::new(BatchMode::Create, true);
    op.behavior = MockBehavior::PatientNotFoundForId {
        id: "PAT_MISSING".to_string(),
    };

    let seen_rows: Arc<Mutex<Vec<RowResult>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_rows_cb = seen_rows.clone();
    let progress_updates: Arc<Mutex<Vec<(usize, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let progress_cb = progress_updates.clone();

    let callbacks = Callbacks {
        on_progress: Arc::new(move |cur, tot| progress_cb.lock().unwrap().push((cur, tot))),
        on_row: Arc::new(move |r| seen_rows_cb.lock().unwrap().push(r)),
        on_log: Arc::new(|_| {}),
    };

    let opts = RunOptions {
        input_path: xlsx,
        mapping,
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let outcome = BatchRunner::run(&mut op, &schema, &mut transport, &store, &opts, &callbacks)
        .await
        .unwrap();

    assert_eq!(outcome.summary.total, 4);
    assert_eq!(outcome.summary.ok_count(), 2);
    assert_eq!(outcome.summary.failed_count(), 2);
    assert_eq!(outcome.summary.skipped_count(), 0);
    assert_eq!(seen_rows.lock().unwrap().len(), 4);
    assert!(!progress_updates.lock().unwrap().is_empty());

    // Verify all report files exist
    let csv_path = outcome.run_dir.join("results.csv");
    let xlsx_path = outcome.run_dir.join("results.xlsx");
    let failed_path = outcome.run_dir.join(FAILED_ROWS_FILENAME);
    let events_path = outcome.run_dir.join("events.jsonl");
    let meta_path = outcome.run_dir.join("run_meta.json");

    assert!(csv_path.exists());
    assert!(xlsx_path.exists());
    assert!(failed_path.exists());
    assert!(events_path.exists());
    assert!(meta_path.exists());
    assert!(outcome.has_results_xlsx);
    assert!(outcome.has_failed_rows_xlsx);

    let meta_json: Value = serde_json::from_str(&fs::read_to_string(&meta_path).unwrap()).unwrap();
    assert_eq!(meta_json["toolId"], json!("mock-tool"));
    assert_eq!(meta_json["workflowId"], json!("mock-clinical"));

    // Verify results.csv has UTF-8 BOM + 4 records
    let csv_bytes = fs::read(&csv_path).unwrap();
    assert!(csv_bytes.starts_with(b"\xEF\xBB\xBF"));
    let mut rdr = csv::Reader::from_reader(&csv_bytes[3..]);
    let csv_rows: Vec<csv::StringRecord> = rdr.records().map(|r| r.unwrap()).collect();
    assert_eq!(csv_rows.len(), 4);
    assert_eq!(&csv_rows[0][1], "PAT_OK");
    assert_eq!(&csv_rows[0][2], "CREATED");
    assert_eq!(&csv_rows[1][2], "INVALID");
    assert_eq!(&csv_rows[2][2], "NO_PATIENT");
    assert_eq!(&csv_rows[3][2], "CREATED");
    assert!(csv_rows[3][6].contains("pulse=250"));

    // Verify results.xlsx has ["Results", "Tổng quan"] and contains all 4 rows
    let mut res_probe = read_mapping_for_headers(&[], "row");
    res_probe.sheet = Some("__probe__".to_string());
    let res_probe_err = reader::read_rows::<fn(_)>(&xlsx_path, &res_probe, None)
        .unwrap_err()
        .to_string();
    assert!(
        res_probe_err.contains(r#"["Results", "Tổng quan"]"#),
        "unexpected sheets in results.xlsx: {res_probe_err}"
    );

    let mut res_map = read_mapping_for_headers(
        &[
            "row",
            "identifier",
            "status",
            "patientId",
            "recordId",
            "message",
            "warnings",
            "timestamp",
        ],
        "row",
    );
    res_map.sheet = Some("Results".to_string());
    let xlsx_rows = reader::read_rows::<fn(_)>(&xlsx_path, &res_map, None).unwrap();
    assert_eq!(xlsx_rows.len(), 4);
    assert_eq!(xlsx_rows[0].cell_str("status"), Some("CREATED"));
    assert_eq!(xlsx_rows[2].cell_str("status"), Some("NO_PATIENT"));

    let mut summary_map = read_mapping_for_headers(&[], "");
    summary_map.sheet = Some("Tổng quan".to_string());
    summary_map.header_row = 2;
    let summary_rows = reader::read_rows::<fn(_)>(&xlsx_path, &summary_map, None).unwrap();
    assert!(
        !summary_rows.is_empty(),
        "Tổng quan sheet should contain summary rows"
    );

    // Verify failed_rows.xlsx has ["Dữ liệu", "Tóm tắt lỗi"] and ONLY the 2 failed rows
    let mut failed_probe = read_mapping_for_headers(&[], "Ngày khám");
    failed_probe.sheet = Some("__probe__".to_string());
    let failed_probe_err = reader::read_rows::<fn(_)>(&failed_path, &failed_probe, None)
        .unwrap_err()
        .to_string();
    assert!(
        failed_probe_err.contains(r#"["Dữ liệu", "Tóm tắt lỗi"]"#),
        "unexpected sheets in failed_rows.xlsx: {failed_probe_err}"
    );

    let mut failed_map = read_mapping_for_headers(
        &["Mã định danh", "Ngày khám", "Mạch", ERROR_COLUMN_HEADER],
        "Ngày khám",
    );
    failed_map.sheet = Some("Dữ liệu".to_string());
    let failed_rows = reader::read_rows::<fn(_)>(&failed_path, &failed_map, None).unwrap();
    assert_eq!(failed_rows.len(), 2);
    assert_eq!(failed_rows[0].cell_str("Mã định danh"), None);
    assert_eq!(failed_rows[0].cell_str("Mạch"), Some("80"));
    assert!(failed_rows[0].cell_str(ERROR_COLUMN_HEADER).is_some());
    assert_eq!(failed_rows[1].cell_str("Mã định danh"), Some("PAT_MISSING"));
    assert_eq!(failed_rows[1].cell_str("Mạch"), Some("88"));
    assert!(
        failed_rows[1]
            .cell_str(ERROR_COLUMN_HEADER)
            .unwrap()
            .contains("No patient found")
    );

    let mut err_summary_map = read_mapping_for_headers(&[], "");
    err_summary_map.sheet = Some("Tóm tắt lỗi".to_string());
    err_summary_map.header_row = 2;
    let err_summary_rows =
        reader::read_rows::<fn(_)>(&failed_path, &err_summary_map, None).unwrap();
    assert!(
        !err_summary_rows.is_empty(),
        "Tóm tắt lỗi sheet should contain summary rows"
    );

    // Verify events.jsonl has 4 compact JSON lines (valid JSON per line)
    let events_text = fs::read_to_string(&events_path).unwrap();
    let event_lines: Vec<Value> = events_text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(event_lines.len(), 4);
    assert_eq!(event_lines[0]["status"], json!("CREATED"));
    assert_eq!(event_lines[2]["status"], json!("NO_PATIENT"));

    // Verify RunRecord inserted in SQLite with tool_id + workflow_id
    let runs = store
        .list_runs(&RunFilter {
            tool_id: Some("mock-tool".to_string()),
            workflow_id: Some("mock-clinical".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(runs.len(), 1);
    let rec = &runs[0];
    assert_eq!(rec.id, outcome.run_id);
    assert_eq!(rec.tool_id, "mock-tool");
    assert_eq!(rec.workflow_id, "mock-clinical");
    assert_eq!(rec.kind, "create");
    assert!(!rec.dry_run);
    assert_eq!(rec.total_rows, 4);
    assert_eq!(rec.ok_count, 2);
    assert_eq!(rec.failed_count, 2);
    assert_eq!(rec.skipped_count, 0);
    assert!(rec.has_results_xlsx);
    assert!(rec.has_failed_rows_xlsx);
}

#[tokio::test]
async fn batch_runner_limit_and_token_expiry_warning() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let throttle = HttpThrottleConfig {
        request_delay: 1.0,
        jitter: 0.3,
        ..HttpThrottleConfig::default()
    };

    assert_eq!(estimate_batch_seconds(10, &throttle), 10.0 * 2.0 * 1.95);
    let warn = token_expiry_warning_from_exp(60, 100, &throttle, Some(0.0)).unwrap();
    assert_eq!(warn.code, MessageCode::LogTokenShort);

    let xlsx = dir.path().join("limit.xlsx");
    write_test_xlsx(
        &xlsx,
        &[
            ("A", "17/06/2026", None),
            ("B", "17/06/2026", None),
            ("C", "17/06/2026", None),
        ],
    );

    let store = SqliteStore::open_in_memory().unwrap();
    let mut transport = MockTransport::default();
    let mut op = MockBatchOp::new(BatchMode::Update, false);

    let logs = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();

    let opts = RunOptions {
        input_path: xlsx,
        mapping: mock_mapping(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: Some(2),
        settings,
        throttle,
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: Some(1), // already expired -> triggers LogTokenShort
    };

    let outcome = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts,
        &Callbacks {
            on_log: Arc::new(move |ev| logs_cb.lock().unwrap().push(ev)),
            ..Callbacks::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(outcome.summary.total, 2);
    assert_eq!(outcome.summary.updated(), 2);
    assert!(!outcome.has_failed_rows_xlsx);
    assert!(
        logs.lock()
            .unwrap()
            .iter()
            .any(|ev| ev.code == Some(MessageCode::LogTokenShort))
    );
}

#[tokio::test]
async fn batch_runner_handles_prepare_error_without_calling_send_or_ledger() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("prep_err.xlsx");
    write_test_xlsx(&xlsx, &[("ERR_PREP", "17/06/2026", Some("70"))]);

    let store = SqliteStore::open_in_memory().unwrap();
    let mut transport = MockTransport::default();
    let ns = ledger_namespace("mock-tool", "mock-clinical");
    let mut op = MockBatchOp::new(BatchMode::Create, true);
    op.behavior = MockBehavior::FailPrepareForId {
        id: "ERR_PREP".to_string(),
    };

    let opts = RunOptions {
        input_path: xlsx,
        mapping: mock_mapping(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let outcome = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert_eq!(outcome.summary.failed_count(), 1);
    assert_eq!(outcome.summary.count(RowStatus::Failed), 1);
    assert_eq!(op.send_calls.load(Ordering::SeqCst), 0);
    assert!(!store.has_pending(&ns).unwrap());
    assert!(outcome.has_failed_rows_xlsx);
}

// ---------------------------------------------------------------------------
// 4. Offline standalone BatchOperation + NoopTransport
// ---------------------------------------------------------------------------

struct OfflineBatchOp {
    processed: usize,
}

#[async_trait::async_trait]
impl BatchOperation for OfflineBatchOp {
    fn tool_id(&self) -> &'static str {
        "offline-cleaner"
    }

    fn workflow_id(&self) -> &'static str {
        "normalize"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Create
    }

    fn uses_ledger(&self) -> bool {
        true
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        row.dedup_key_for("Mã định danh", Some("Ngày khám"))
    }

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        _transport: DynTransport<'_>,
    ) -> Result<PreparedRow, NexaError> {
        let ident = row.identifier().unwrap_or_default();
        let dt = row
            .raw
            .get("Ngày khám")
            .map(|c| c.to_raw_string())
            .filter(|s| !s.trim().is_empty());
        let key = nexa_tabular::excel::reader::make_dedup_key(Some(&ident), dt.as_deref());
        let payload = json!({
            "identifier": ident,
            "pulse": row.values.get("pulse").cloned().unwrap_or(Value::Null),
        });
        Ok(PreparedRow::ready(row.row_index, Some(ident.clone()), key, payload).with_who(ident))
    }

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        _transport: DynTransport<'_>,
    ) -> Result<SendOutcome, NexaError> {
        self.processed += 1;
        Ok(SendOutcome::new(Some(json!(format!(
            "local-{}",
            prepared.row_index
        )))))
    }
}

#[tokio::test]
async fn noop_transport_offline_batch_writes_results_and_run_history() {
    // 1. Verify NoopTransport refuses all HTTP requests with NexaError::Config
    let mut noop = NoopTransport;
    assert!(!noop.is_cancelled());
    for res in [
        noop.get_json("/ping", &[]).await,
        noop.post_json("/ping", &json!({})).await,
        noop.put_json("/ping", &json!({})).await,
        noop.delete_json("/ping").await,
        noop.post_empty("/ping").await,
        noop.post_multipart_text("/ping", &[("k", "v".to_string())])
            .await,
    ] {
        match res {
            Err(NexaError::Config(msg)) => {
                assert!(msg.contains("offline batch cannot issue HTTP requests"));
            }
            other => panic!("expected NexaError::Config from NoopTransport, got {other:?}"),
        }
    }

    // 2. Run a standalone offline BatchOperation via BatchRunner + NoopTransport
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("offline.xlsx");
    write_test_xlsx(
        &xlsx,
        &[
            ("OFFLINE_01", "17/06/2026", Some("72")),
            ("OFFLINE_02", "18/06/2026", Some("80")),
        ],
    );

    let store = SqliteStore::open_in_memory().unwrap();
    let mut op = OfflineBatchOp { processed: 0 };
    let opts = RunOptions {
        input_path: xlsx,
        mapping: mock_mapping(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings: settings.clone(),
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let outcome = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut noop,
        &store,
        &opts,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert_eq!(op.processed, 2);
    assert_eq!(outcome.tool_id, "offline-cleaner");
    assert_eq!(outcome.workflow_id, "normalize");
    assert_eq!(outcome.summary.created(), 2);
    assert_eq!(outcome.summary.failed_count(), 0);
    assert!(outcome.has_results_xlsx);
    assert!(outcome.run_dir.join("results.xlsx").exists());
    assert!(
        outcome
            .run_dir
            .starts_with(settings.tool_output_dir("offline-cleaner").unwrap()),
        "expected run_dir under <output_dir>/offline-cleaner/, got {:?}",
        outcome.run_dir
    );

    let meta_json: Value =
        serde_json::from_str(&fs::read_to_string(outcome.run_dir.join("run_meta.json")).unwrap())
            .unwrap();
    assert_eq!(meta_json["toolId"], json!("offline-cleaner"));
    assert_eq!(meta_json["workflowId"], json!("normalize"));

    let ns = ledger_namespace("offline-cleaner", "normalize");
    assert_eq!(
        store.get_state(&ns, "OFFLINE_01|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store
            .lookup_record_id(&ns, "OFFLINE_01|17/06/2026")
            .unwrap(),
        Some("local-2".to_string())
    );

    let runs = store
        .list_runs(&RunFilter {
            tool_id: Some("offline-cleaner".to_string()),
            workflow_id: Some("normalize".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, outcome.run_id);
    assert_eq!(runs[0].tool_id, "offline-cleaner");
    assert_eq!(runs[0].workflow_id, "normalize");
    assert_eq!(runs[0].ok_count, 2);
    assert!(runs[0].has_results_xlsx);
}

// ---------------------------------------------------------------------------
// 5. ExportRunner: pagination, detail-fetch gating, cancellation, ExportEta
// ---------------------------------------------------------------------------

struct MockExportJob {
    pages: Vec<ExportPage>,
    pages_fetched: Vec<usize>,
    detail_calls: Vec<String>,
    cancel_after_page: Option<(usize, CancellationToken)>,
}

#[async_trait::async_trait]
impl ExportJob for MockExportJob {
    fn tool_id(&self) -> &'static str {
        "mock-export-tool"
    }

    fn workflow_id(&self) -> &'static str {
        "mock-export"
    }

    fn page_size(&self) -> usize {
        2
    }

    async fn fetch_page(
        &mut self,
        page: usize,
        _page_size: usize,
        transport: DynTransport<'_>,
    ) -> Result<ExportPage, NexaError> {
        let _ = transport
            .get_json("/mock/export", &[("page", page.to_string())])
            .await?;
        self.pages_fetched.push(page);
        let res = self.pages.get(page - 1).cloned().unwrap_or_default();
        if let Some((trigger_page, ref tok)) = self.cancel_after_page
            && page == trigger_page
        {
            tok.cancel();
        }
        Ok(res)
    }

    async fn fetch_detail(
        &mut self,
        item: &ExportItem,
        transport: DynTransport<'_>,
    ) -> Result<BTreeMap<String, Value>, NexaError> {
        let rid = item.record_id.clone().unwrap_or_default();
        let _ = transport
            .get_json(&format!("/mock/export/{rid}"), &[])
            .await?;
        self.detail_calls.push(rid.clone());
        let mut map = BTreeMap::new();
        map.insert("pulse".to_string(), json!(72));
        map.insert("note".to_string(), json!(format!("detail-{rid}")));
        Ok(map)
    }
}

fn sample_export_pages() -> Vec<ExportPage> {
    let make_item = |id: &str, date: &str, rid: &str| {
        let mut fields = BTreeMap::new();
        fields.insert("medicalIdentifierCode".to_string(), json!(id));
        fields.insert("examinationDate".to_string(), json!(date));
        ExportItem {
            record_id: Some(rid.to_string()),
            fields,
        }
    };
    vec![
        ExportPage {
            items: vec![
                make_item("ID1", "01/06/2026", "101"),
                make_item("ID2", "02/06/2026", "102"),
            ],
            total_count: Some(3),
            has_more: true,
        },
        ExportPage {
            items: vec![make_item("ID3", "03/06/2026", "103")],
            total_count: Some(3),
            has_more: false,
        },
    ]
}

#[tokio::test]
async fn export_runner_paginates_and_gates_detail_fetch() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store = SqliteStore::open_in_memory().unwrap();
    let mut transport = MockTransport::default();

    // 1. Summary-only fields -> zero fetch_detail calls
    let summary_fields = vec![MOCK_FIELDS[0], MOCK_FIELDS[1]];
    assert!(!requires_detail_fetch(&summary_fields));

    let csv_out = dir.path().join("summary.csv");
    let mut job_summary = MockExportJob {
        pages: sample_export_pages(),
        pages_fetched: Vec::new(),
        detail_calls: Vec::new(),
        cancel_after_page: None,
    };

    let progresses: Arc<Mutex<Vec<ExportProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let prog_cb = progresses.clone();

    let res_summary = ExportRunner::run(
        &mut job_summary,
        &mut transport,
        Some(&store),
        &ExportOptions {
            out_path: csv_out.clone(),
            format: ExportFormat::Csv,
            fields: summary_fields,
            language: Language::En,
            limit: None,
            settings: settings.clone(),
            cancel: CancellationToken::new(),
        },
        &ExportCallbacks {
            on_progress: Arc::new(move |p| prog_cb.lock().unwrap().push(p)),
            ..ExportCallbacks::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(res_summary.tool_id, "mock-export-tool");
    assert_eq!(res_summary.workflow_id, "mock-export");
    assert_eq!(res_summary.exported_count, 3);
    assert_eq!(res_summary.pages_fetched, 2);
    assert_eq!(res_summary.detail_fetches, 0);
    assert!(!res_summary.aborted);
    assert_eq!(job_summary.pages_fetched, vec![1, 2]);
    assert!(job_summary.detail_calls.is_empty());
    assert_eq!(progresses.lock().unwrap().len(), 3);
    assert_eq!(progresses.lock().unwrap()[2].percent, Some(100.0));

    let csv_text = fs::read_to_string(&csv_out).unwrap();
    assert!(csv_text.contains("Identifier,Exam Date"));
    assert!(csv_text.contains("ID1,01/06/2026"));
    assert!(csv_text.contains("ID3,03/06/2026"));

    // 2. Selecting a RequiresDetailFetch field -> triggers fetch_detail per item
    let detail_fields = vec![MOCK_FIELDS[0], MOCK_FIELDS[2], MOCK_FIELDS[3]];
    assert!(requires_detail_fetch(&detail_fields));

    let xlsx_out = dir.path().join("detail.xlsx");
    let mut job_detail = MockExportJob {
        pages: sample_export_pages(),
        pages_fetched: Vec::new(),
        detail_calls: Vec::new(),
        cancel_after_page: None,
    };

    let res_detail = ExportRunner::run(
        &mut job_detail,
        &mut transport,
        Some(&store),
        &ExportOptions {
            out_path: xlsx_out.clone(),
            format: ExportFormat::Xlsx,
            fields: detail_fields,
            language: Language::Vi,
            limit: None,
            settings,
            cancel: CancellationToken::new(),
        },
        &ExportCallbacks::default(),
    )
    .await
    .unwrap();

    assert_eq!(res_detail.exported_count, 3);
    assert_eq!(res_detail.detail_fetches, 3);
    assert_eq!(job_detail.detail_calls, vec!["101", "102", "103"]);
    assert!(xlsx_out.exists());

    let detail_map = read_mapping_for_headers(&["Mã định danh", "Mạch", "Ghi chú"], "Mã định danh");
    let read_back = reader::read_rows::<fn(_)>(&xlsx_out, &detail_map, None).unwrap();
    assert_eq!(read_back.len(), 3);
    assert_eq!(read_back[0].cell_str("Ghi chú"), Some("detail-101"));
    assert_eq!(read_back[2].cell_str("Mạch"), Some("72"));
}

#[tokio::test]
async fn export_runner_cancellation_mid_pagination_flushes_partial_output() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let cancel = CancellationToken::new();
    let mut transport = MockTransport::default();

    // Cancel fires right after page 1 is fetched, so item 1 in page 1 stops on cancel check before detail fetch
    let mut job = MockExportJob {
        pages: sample_export_pages(),
        pages_fetched: Vec::new(),
        detail_calls: Vec::new(),
        cancel_after_page: Some((1, cancel.clone())),
    };

    let out_path = dir.path().join("partial.csv");
    let res = ExportRunner::run(
        &mut job,
        &mut transport,
        None,
        &ExportOptions {
            out_path: out_path.clone(),
            format: ExportFormat::Csv,
            fields: vec![MOCK_FIELDS[0], MOCK_FIELDS[2]],
            language: Language::En,
            limit: None,
            settings,
            cancel,
        },
        &ExportCallbacks::default(),
    )
    .await
    .unwrap();

    assert!(res.aborted);
    assert_eq!(res.pages_fetched, 1);
    assert_eq!(res.exported_count, 0);
    assert!(job.detail_calls.is_empty());
    assert!(out_path.exists());
}

#[test]
fn export_eta_progress_and_remaining_time_calculation() {
    let mut eta = ExportEta::new(Some(100));
    assert_eq!(eta.progress_ratio(), Some(0.0));
    assert_eq!(eta.percent(), Some(0.0));
    assert_eq!(eta.eta_seconds_at(Duration::from_secs(5)), None);

    eta.update(25, None);
    assert_eq!(eta.progress_ratio(), Some(0.25));
    assert_eq!(eta.percent(), Some(25.0));
    assert!((eta.rows_per_sec_at(Duration::from_secs(5)) - 5.0).abs() < 1e-9);
    // 75 remaining at 5 rows/sec => 15.0 seconds remaining
    assert!((eta.eta_seconds_at(Duration::from_secs(5)).unwrap() - 15.0).abs() < 1e-9);

    eta.update(100, None);
    assert_eq!(eta.progress_ratio(), Some(1.0));
    assert_eq!(eta.eta_seconds_at(Duration::from_secs(20)), Some(0.0));

    let zero_total = ExportEta::new(Some(0));
    assert_eq!(zero_total.progress_ratio(), Some(1.0));
    assert_eq!(zero_total.eta_seconds_at(Duration::from_secs(1)), Some(0.0));

    let unknown_total = ExportEta::new(None);
    assert_eq!(unknown_total.progress_ratio(), None);
    assert_eq!(unknown_total.eta_seconds_at(Duration::from_secs(1)), None);
}

// ---------------------------------------------------------------------------
// 6. RunLock mutual exclusion
// ---------------------------------------------------------------------------

#[test]
fn run_lock_enforces_mutual_exclusion_until_dropped() {
    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("nexa.lock");

    let guard = RunLock::acquire(&lock_path).unwrap();
    let second = RunLock::acquire(&lock_path);
    assert!(
        matches!(second, Err(NexaError::AlreadyRunning)),
        "expected AlreadyRunning while RunLock is held"
    );

    drop(guard);

    let reacquired = RunLock::acquire(&lock_path);
    assert!(
        reacquired.is_ok(),
        "RunLock must be re-acquirable after drop"
    );

    // Also verify acquire_for_settings and per-tool acquire_for_tool
    drop(reacquired);
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let g1 = RunLock::acquire_for_settings(&settings).unwrap();
    assert!(matches!(
        RunLock::acquire_for_settings(&settings),
        Err(NexaError::AlreadyRunning)
    ));
    drop(g1);

    let t1 = RunLock::acquire_for_tool(&settings, "mock-tool").unwrap();
    assert!(matches!(
        RunLock::acquire_for_tool(&settings, "mock-tool"),
        Err(NexaError::AlreadyRunning)
    ));
    // Unrelated tool is not blocked by mock-tool's lock
    let t2 = RunLock::acquire_for_tool(&settings, "other-tool").unwrap();
    drop(t2);
    drop(t1);

    // Quick sanity check on PK zip header for any generated xlsx if needed
    let mut header = [0u8; 2];
    let dummy_xlsx = dir.path().join("dummy.xlsx");
    write_test_xlsx(&dummy_xlsx, &[("1", "01/01/2026", None)]);
    File::open(&dummy_xlsx)
        .unwrap()
        .read_exact(&mut header)
        .unwrap();
    assert_eq!(&header, b"PK");
}

#[test]
fn xlsx_report_sink_handles_zero_rows_with_valid_summary_sheet() {
    use nexa_batch::report::{ReportContext, ReportSink, XlsxReportSink};
    use nexa_batch::runner::RunSummary;

    let dir = tempdir().unwrap();
    let mapping = mock_mapping();
    let summary = RunSummary::default();
    let ctx = ReportContext {
        tool_id: "mock-tool",
        workflow_id: "mock-clinical",
        mode: BatchMode::Create,
        dry_run: true,
        run_id: "run-empty",
        run_dir: dir.path(),
        started_at: "2026-12-01T10:00:00",
        duration_ms: 0,
        summary: &summary,
        results: &[],
        raw_rows: &[],
        mapping: &mapping,
    };

    XlsxReportSink.write(&ctx).unwrap();
    let xlsx_path = dir.path().join("results.xlsx");
    assert!(xlsx_path.exists());

    let mut probe = read_mapping_for_headers(&[], "row");
    probe.sheet = Some("__probe__".to_string());
    let err = reader::read_rows::<fn(_)>(&xlsx_path, &probe, None)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(r#"["Results", "Tổng quan"]"#),
        "unexpected sheets: {err}"
    );

    let mut res_map = read_mapping_for_headers(
        &[
            "row",
            "identifier",
            "status",
            "patientId",
            "recordId",
            "message",
            "warnings",
            "timestamp",
        ],
        "row",
    );
    res_map.sheet = Some("Results".to_string());
    let rows = reader::read_rows::<fn(_)>(&xlsx_path, &res_map, None).unwrap();
    assert!(rows.is_empty());

    let mut summary_map = read_mapping_for_headers(&[], "");
    summary_map.sheet = Some("Tổng quan".to_string());
    summary_map.header_row = 2;
    let summary_rows = reader::read_rows::<fn(_)>(&xlsx_path, &summary_map, None).unwrap();
    assert!(!summary_rows.is_empty());
}

#[tokio::test]
async fn send_uncertain_outcome_emits_pending_verify_and_keeps_ledger_pending() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let input_path = dir.path().join("uncertain.xlsx");
    write_test_xlsx(
        &input_path,
        &[
            ("ID-UNCERTAIN", "01/06/2026", None),
            ("ID-OK", "01/06/2026", None),
        ],
    );

    let store = SqliteStore::open_in_memory().unwrap();
    let mut op = MockBatchOp::new(BatchMode::Create, true);
    op.behavior = MockBehavior::UncertainSendForId {
        id: "ID-UNCERTAIN".to_string(),
    };
    let mut transport = MockTransport::default();
    let opts = RunOptions {
        input_path,
        mapping: mock_mapping(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let out = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert!(!out.summary.aborted);
    assert_eq!(out.summary.count(RowStatus::PendingVerify), 1);
    assert_eq!(out.summary.created(), 1);
    assert!(out.has_failed_rows_xlsx);
    assert_eq!(out.results[0].status, RowStatus::PendingVerify);
    assert_eq!(
        out.results[0].msgs[0].code,
        MessageCode::RowUncertainOutcome
    );
    assert_eq!(out.results[1].status, RowStatus::Created);

    let ns = ledger_namespace("mock-tool", "mock-clinical");
    assert_eq!(
        store.get_state(&ns, "ID-UNCERTAIN|01/06/2026").unwrap(),
        Some(LedgerState::Pending)
    );
    assert_eq!(
        store.get_state(&ns, "ID-OK|01/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    let pending = store.list_pending(&ns).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].last_run_id.as_deref(), Some(out.run_id.as_str()));
    assert_eq!(
        pending[0].last_error_code.as_deref(),
        Some(PENDING_ERR_UNCERTAIN_5XX)
    );
}

#[tokio::test]
async fn reset_ledger_leaves_entries_intact_when_locked_or_workbook_missing() {
    use nexa_platform::storage::ToolPreference;

    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("valid.xlsx");
    write_test_xlsx(&xlsx, &[("ID-KEEP", "17/06/2026", Some("70"))]);

    let store = SqliteStore::open_in_memory().unwrap();
    let ns = ledger_namespace("mock-tool", "mock-clinical");
    store
        .mark_done(&ns, "ID-KEEP|17/06/2026", Some("10"), Some("20"), 1.0)
        .unwrap();

    // 1. Locked by another run -> AlreadyRunning, ledger intact.
    let guard = RunLock::acquire_for_tool(&settings, "mock-tool").unwrap();
    let mut op = MockBatchOp::new(BatchMode::Create, true);
    let mut transport = MockTransport::default();
    let opts_locked = RunOptions {
        input_path: xlsx.clone(),
        mapping: mock_mapping(),
        mode: ExecutionMode::DryRun,
        limit: None,
        settings: settings.clone(),
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: true,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };
    let err = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts_locked,
        &Callbacks::default(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, NexaError::AlreadyRunning));
    assert_eq!(
        store.get_state(&ns, "ID-KEEP|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    drop(guard);

    // 2. Missing workbook -> error before ledger reset, ledger intact.
    let opts_missing = RunOptions {
        input_path: dir.path().join("missing.xlsx"),
        ..opts_locked.clone()
    };
    assert!(
        BatchRunner::run(
            &mut op,
            &MockSchema,
            &mut transport,
            &store,
            &opts_missing,
            &Callbacks::default(),
        )
        .await
        .is_err()
    );
    assert_eq!(
        store.get_state(&ns, "ID-KEEP|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );

    // 3. Disabled tool -> ToolDisabled before ledger reset, ledger intact.
    store
        .upsert_tool_preference(&ToolPreference {
            tool_id: "mock-tool".to_string(),
            enabled: false,
            pinned: false,
            sort_order: None,
            updated_at: "2026-12-06T00:00:00Z".to_string(),
        })
        .unwrap();
    let err = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts_locked,
        &Callbacks::default(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, NexaError::ToolDisabled { .. }));
    assert_eq!(
        store.get_state(&ns, "ID-KEEP|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );

    // 4. Unlocked, enabled, valid workbook -> ledger is reset before processing.
    store
        .upsert_tool_preference(&ToolPreference {
            tool_id: "mock-tool".to_string(),
            enabled: true,
            pinned: false,
            sort_order: None,
            updated_at: "2026-12-06T00:00:00Z".to_string(),
        })
        .unwrap();
    let out = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts_locked,
        &Callbacks::default(),
    )
    .await
    .unwrap();
    assert_eq!(out.summary.count(RowStatus::DryRunOk), 1);
    assert_eq!(store.get_state(&ns, "ID-KEEP|17/06/2026").unwrap(), None);
}

#[tokio::test]
async fn batch_runner_rejects_disabled_tool_after_lock() {
    use nexa_platform::storage::ToolPreference;

    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("input.xlsx");
    write_test_xlsx(&xlsx, &[("ID-1", "17/06/2026", Some("75"))]);

    let store = SqliteStore::open_in_memory().unwrap();
    store
        .upsert_tool_preference(&ToolPreference {
            tool_id: "mock-tool".to_string(),
            enabled: false,
            pinned: false,
            sort_order: None,
            updated_at: "2026-12-06T00:00:00Z".to_string(),
        })
        .unwrap();

    let mut op = MockBatchOp::new(BatchMode::Create, true);
    let mut transport = MockTransport::default();
    let opts = RunOptions {
        input_path: xlsx,
        mapping: mock_mapping(),
        mode: ExecutionMode::DryRun,
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let err = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts,
        &Callbacks::default(),
    )
    .await
    .unwrap_err();
    match err {
        NexaError::ToolDisabled { tool_id } => assert_eq!(tool_id, "mock-tool"),
        other => panic!("expected ToolDisabled, got {other:?}"),
    }
    assert_eq!(op.prepare_calls.load(Ordering::SeqCst), 0);
    assert_eq!(op.send_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn failing_report_sink_still_runs_other_sinks_and_records_run() {
    use nexa_batch::report::{
        EventLogSink, ReportContext, ReportSink, RunMetaSink, write_all_reports,
    };
    use nexa_platform::events::{LogEvent, LogLevel};

    struct FailingSink;
    impl ReportSink for FailingSink {
        fn write(&self, _ctx: &ReportContext<'_>) -> Result<(), NexaError> {
            Err(NexaError::Excel("simulated sink failure".to_string()))
        }
    }

    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("sink_test.xlsx");
    write_test_xlsx(&xlsx, &[("ID-SINK", "17/06/2026", Some("75"))]);

    let store = SqliteStore::open_in_memory().unwrap();
    let mut op = MockBatchOp::new(BatchMode::Create, true);
    let mut transport = MockTransport::default();
    let opts = RunOptions {
        input_path: xlsx,
        mapping: mock_mapping(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let logs: Arc<Mutex<Vec<LogEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();
    let callbacks = Callbacks {
        on_log: Arc::new(move |ev| logs_cb.lock().unwrap().push(ev)),
        ..Callbacks::default()
    };
    let sinks: Vec<Box<dyn ReportSink>> = vec![
        Box::new(FailingSink),
        Box::new(EventLogSink),
        Box::new(RunMetaSink),
    ];

    let outcome = BatchRunner::run_with_sinks(
        &mut op,
        &MockSchema,
        &mut transport,
        &store,
        &opts,
        &callbacks,
        &sinks,
    )
    .await
    .unwrap();

    assert!(outcome.run_id.starts_with("mock-tool-run-"));
    assert!(outcome.run_dir.join("events.jsonl").is_file());
    assert!(outcome.run_dir.join("run_meta.json").is_file());
    assert!(logs.lock().unwrap().iter().any(|ev| {
        ev.level == LogLevel::Warning
            && ev
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("simulated sink failure"))
    }));

    let runs = store
        .list_runs(&RunFilter {
            tool_id: Some("mock-tool".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, outcome.run_id);
    assert_eq!(runs[0].ok_count, 1);

    // write_all_reports also runs every sink even while propagating the first Err.
    let raw_rows = reader::read_rows::<fn(_)>(&opts.input_path, &opts.mapping, None).unwrap();
    let separate_dir = dir.path().join("direct-write");
    let ctx = ReportContext {
        tool_id: "mock-tool",
        workflow_id: "mock-clinical",
        mode: BatchMode::Create,
        dry_run: false,
        run_id: &outcome.run_id,
        run_dir: &separate_dir,
        started_at: &outcome.started_at,
        duration_ms: outcome.duration_ms,
        summary: &outcome.summary,
        results: &outcome.results,
        raw_rows: &raw_rows,
        mapping: &opts.mapping,
    };
    let err = write_all_reports(&ctx, &sinks).unwrap_err();
    assert!(err.to_string().contains("simulated sink failure"));
    assert!(separate_dir.join("events.jsonl").is_file());
    assert!(separate_dir.join("run_meta.json").is_file());
}

#[tokio::test]
async fn mid_batch_rate_limited_and_auth_expired_abort_cleanly() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("abort_mid.xlsx");
    write_test_xlsx(
        &xlsx,
        &[
            ("ID-1", "17/06/2026", Some("72")),
            ("ID-2", "17/06/2026", Some("74")),
            ("ID-3", "17/06/2026", Some("76")),
        ],
    );
    let ns = ledger_namespace("mock-tool", "mock-clinical");

    // 1. RateLimited on execute_send for row 2: row 2 stays Pending, row 3 never runs, aborted = true.
    let store1 = SqliteStore::open_in_memory().unwrap();
    let mut op1 = MockBatchOp::new(BatchMode::Create, true);
    op1.behavior = MockBehavior::RateLimitedSendForId {
        id: "ID-2".to_string(),
    };
    let mut transport1 = MockTransport::default();
    let opts1 = RunOptions {
        input_path: xlsx.clone(),
        mapping: mock_mapping(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings: settings.clone(),
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let out1 = BatchRunner::run(
        &mut op1,
        &MockSchema,
        &mut transport1,
        &store1,
        &opts1,
        &Callbacks::default(),
    )
    .await
    .unwrap();
    assert!(out1.summary.aborted);
    assert!(out1.summary.abort_reason.contains("rate limited"));
    assert_eq!(out1.summary.created(), 1);
    assert_eq!(out1.summary.count(RowStatus::RateLimited), 1);
    assert_eq!(out1.results.len(), 2);
    assert_eq!(op1.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(op1.send_calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        store1.get_state(&ns, "ID-1|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store1.get_state(&ns, "ID-2|17/06/2026").unwrap(),
        Some(LedgerState::Pending)
    );
    assert_eq!(store1.get_state(&ns, "ID-3|17/06/2026").unwrap(), None);

    // 2. AuthExpired on prepare_row for row 2: row 3 never runs, aborted = true.
    let store2 = SqliteStore::open_in_memory().unwrap();
    let mut op2 = MockBatchOp::new(BatchMode::Create, true);
    op2.behavior = MockBehavior::AuthExpiredPrepareForId {
        id: "ID-2".to_string(),
    };
    let mut transport2 = MockTransport::default();
    let out2 = BatchRunner::run(
        &mut op2,
        &MockSchema,
        &mut transport2,
        &store2,
        &opts1,
        &Callbacks::default(),
    )
    .await
    .unwrap();
    assert!(out2.summary.aborted);
    assert!(out2.summary.abort_reason.contains("token expired"));
    assert_eq!(out2.summary.created(), 1);
    assert_eq!(out2.summary.count(RowStatus::AuthExpired), 1);
    assert_eq!(out2.results.len(), 2);
    assert_eq!(op2.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(op2.send_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        store2.get_state(&ns, "ID-1|17/06/2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(store2.get_state(&ns, "ID-2|17/06/2026").unwrap(), None);
}

#[test]
fn csv_sinks_neutralize_formula_prefixes_while_keeping_negative_numbers() {
    use nexa_batch::report::{CsvReportSink, ReportContext, ReportSink};
    use nexa_batch::runner::RunSummary;

    let dir = tempdir().unwrap();
    let mapping = mock_mapping();
    let summary = RunSummary::default();

    let mut r1 = RowResult::new(2, Some("=CMD()".to_string()), RowStatus::Created);
    r1.patient_id = Some(json!("+1"));
    r1.record_id = Some(json!(-42.5));
    r1.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail("@SUM(1,2)")];
    r1.warnings = vec![Msg::new(MessageCode::Passthrough).with_detail("-1+1")];
    r1.timestamp = "2026-12-06T10:00:00".to_string();

    let mut r2 = RowResult::new(3, Some("\t=2+2".to_string()), RowStatus::Failed);
    r2.patient_id = Some(json!("\r=3+3"));
    r2.record_id = Some(json!(-42));
    r2.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail("-inf")];
    r2.warnings = vec![Msg::new(MessageCode::Passthrough).with_detail("-NaN")];
    r2.timestamp = "---".to_string();

    let results = vec![r1, r2];
    let ctx = ReportContext {
        tool_id: "mock-tool",
        workflow_id: "mock-clinical",
        mode: BatchMode::Create,
        dry_run: true,
        run_id: "run-csv-escape",
        run_dir: dir.path(),
        started_at: "2026-12-06T10:00:00",
        duration_ms: 10,
        summary: &summary,
        results: &results,
        raw_rows: &[],
        mapping: &mapping,
    };

    CsvReportSink.write(&ctx).unwrap();

    let csv_bytes = fs::read(dir.path().join("results.csv")).unwrap();
    assert!(csv_bytes.starts_with(b"\xEF\xBB\xBF"));
    let mut rdr = csv::Reader::from_reader(&csv_bytes[3..]);
    let records: Vec<Vec<String>> = rdr
        .records()
        .map(|r| r.unwrap().iter().map(str::to_string).collect())
        .collect();

    assert_eq!(records.len(), 2);
    assert_eq!(
        records[0],
        vec![
            "2",
            "'=CMD()",
            "CREATED",
            "'+1",
            "-42.5",
            "'@SUM(1,2)",
            "'-1+1",
            "2026-12-06T10:00:00",
        ]
    );
    assert_eq!(
        records[1],
        vec![
            "3", "'\t=2+2", "FAILED", "'\r=3+3", "-42", "'-inf", "'-NaN", "'---",
        ]
    );
}

#[tokio::test]
async fn sanitize_artifact_relpath_blocks_traversal_and_drive_prefixes() {
    // Unsafe paths must be rejected uniformly on Unix and Windows.
    for unsafe_path in [
        "",
        ".",
        "./",
        "..",
        "../escape.json",
        "sub/../../escape.json",
        "sub\\..\\escape.json",
        "/etc/passwd",
        "\\windows\\system32",
        "\\\\server\\share\\file.json",
        "C:foo",
        "C:foo\\bar.json",
        "C:\\foo.json",
        "c:/foo.json",
        "bad\0name.json",
    ] {
        assert_eq!(
            sanitize_artifact_relpath(unsafe_path),
            None,
            "expected unsafe artifact path {unsafe_path:?} to be rejected"
        );
    }

    // Safe relative paths stay accepted.
    for safe_path in [
        "first_search_response.json",
        "./first_search_response.json",
        "debug/row_2.json",
        "debug/./row_2.json",
    ] {
        assert_eq!(
            sanitize_artifact_relpath(safe_path),
            Some(Path::new(safe_path)),
            "expected safe artifact path {safe_path:?} to be accepted"
        );
    }

    // End-to-end verification through BatchRunner: unsafe artifacts are ignored while safe ones write.
    struct ArtifactOp;

    #[async_trait::async_trait]
    impl BatchOperation for ArtifactOp {
        fn tool_id(&self) -> &'static str {
            "artifact-tool"
        }
        fn workflow_id(&self) -> &'static str {
            "artifact-wf"
        }
        fn mode(&self) -> BatchMode {
            BatchMode::Create
        }
        fn uses_ledger(&self) -> bool {
            false
        }
        fn dedup_key(&self, row: &RawRow) -> String {
            row.dedup_key_for("Mã định danh", Some("Ngày khám"))
        }
        async fn prepare_row(
            &mut self,
            row: &CoercedRow,
            _transport: DynTransport<'_>,
        ) -> Result<PreparedRow, NexaError> {
            Ok(PreparedRow::ready(
                row.row_index,
                row.identifier(),
                "k".to_string(),
                json!({ "ok": true }),
            )
            .with_artifacts(vec![
                ("../escaped.json".to_string(), json!({ "bad": 1 })),
                ("C:drive_rel.json".to_string(), json!({ "bad": 2 })),
                ("\\rooted.json".to_string(), json!({ "bad": 3 })),
                ("nested/safe.json".to_string(), json!({ "good": true })),
            ]))
        }
        async fn execute_send(
            &mut self,
            _prepared: &PreparedRow,
            _transport: DynTransport<'_>,
        ) -> Result<SendOutcome, NexaError> {
            Ok(SendOutcome::new(None))
        }
    }

    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let xlsx = dir.path().join("artifacts.xlsx");
    write_test_xlsx(&xlsx, &[("ART-1", "17/06/2026", Some("75"))]);

    let store = SqliteStore::open_in_memory().unwrap();
    let mut op = ArtifactOp;
    let mut noop = NoopTransport;
    let opts = RunOptions {
        input_path: xlsx,
        mapping: mock_mapping(),
        mode: ExecutionMode::DryRun,
        limit: None,
        settings,
        throttle: HttpThrottleConfig::default(),
        retry_pending: false,
        reset_ledger: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let outcome = BatchRunner::run(
        &mut op,
        &MockSchema,
        &mut noop,
        &store,
        &opts,
        &Callbacks::default(),
    )
    .await
    .unwrap();

    assert!(outcome.run_dir.join("nested/safe.json").is_file());
    assert!(
        !outcome
            .run_dir
            .parent()
            .unwrap()
            .join("escaped.json")
            .exists()
    );
    let top_level_names: HashSet<String> = fs::read_dir(&outcome.run_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!top_level_names.contains("C:drive_rel.json"));
    assert!(!top_level_names.contains("\\rooted.json"));
    assert!(!top_level_names.contains("rooted.json"));
}
