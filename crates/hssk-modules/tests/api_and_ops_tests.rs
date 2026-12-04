//! Mock `ApiTransport` tests for `medical_history::api` and `medical_history::ops`.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use indexmap::IndexMap;
use serde_json::{Value, json};
use tempfile::tempdir;

use hssk_jobs::mode::{ExecutionMode, LiveConfirmation};
use hssk_jobs::operation::{BatchMode, CoercedRow};
use hssk_jobs::runner::{BatchRunner, Callbacks, RunOptions};
use hssk_platform::CancellationToken;
use hssk_platform::api::transport::ApiTransport;
use hssk_platform::auth::ProfileData;
use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;
use hssk_platform::events::{MessageCode, RowStatus};
use hssk_platform::storage::{LedgerState, SqliteStore, StateStore};
use hssk_schema::mapping::{MultiMatchPolicy, SearchSpec, parse_mapping_for_schema};

use hssk_modules::medical_history::MedicalHistoryModule;
use hssk_modules::medical_history::api::{
    CREATE_PATH, DELETE_PATH, DETAIL_PATH, SEARCH_FIELDS, SEARCH_PATH, UPDATE_PATH, create_exam,
    delete_record, fetch_record_detail, resolve_patient, update_record,
};
use hssk_modules::traits::ClinicalModule;

fn block_on_ready<F: Future>(fut: F) -> F::Output {
    fn noop(_: *const ()) {}
    fn clone_waker(ptr: *const ()) -> RawWaker {
        RawWaker::new(ptr, &VTABLE)
    }
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone_waker, noop, noop, noop);
    // SAFETY: noop vtable performs no dereferences or drops.
    let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("mock transport future unexpectedly returned Poll::Pending"),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum RecordedCall {
    Get { path: String },
    Post { path: String, body: Value },
    PostEmpty { path: String },
}

enum MockReply {
    Json(Value),
    Err(HsskError),
}

struct MockTransport {
    replies: VecDeque<MockReply>,
    calls: Vec<RecordedCall>,
    cancelled: bool,
}

impl MockTransport {
    fn with_json(items: Vec<Value>) -> Self {
        Self::with_replies(items.into_iter().map(MockReply::Json).collect())
    }

    fn with_replies(replies: Vec<MockReply>) -> Self {
        Self {
            replies: replies.into_iter().collect(),
            calls: Vec::new(),
            cancelled: false,
        }
    }

    fn next_reply(&mut self) -> Result<Value, HsskError> {
        match self.replies.pop_front() {
            Some(MockReply::Json(v)) => Ok(v),
            Some(MockReply::Err(e)) => Err(e),
            None => panic!("MockTransport ran out of stubbed replies"),
        }
    }
}

#[async_trait::async_trait]
impl ApiTransport for MockTransport {
    async fn get_json(
        &mut self,
        path: &str,
        _query: &[(&str, String)],
    ) -> Result<Value, HsskError> {
        self.calls.push(RecordedCall::Get {
            path: path.to_string(),
        });
        self.next_reply()
    }

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError> {
        self.calls.push(RecordedCall::Post {
            path: path.to_string(),
            body: body.clone(),
        });
        self.next_reply()
    }

    async fn put_json(&mut self, _path: &str, _body: &Value) -> Result<Value, HsskError> {
        unreachable!("medical_history uses POST/GET only")
    }

    async fn delete_json(&mut self, _path: &str) -> Result<Value, HsskError> {
        unreachable!("medical_history delete uses post_empty")
    }

    async fn post_empty(&mut self, path: &str) -> Result<Value, HsskError> {
        self.calls.push(RecordedCall::PostEmpty {
            path: path.to_string(),
        });
        self.next_reply()
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn parity_dir() -> PathBuf {
    repo_root().join("tests/fixtures/parity")
}

#[test]
fn resolve_patient_prefers_exact_echoed_match_and_sends_all_search_fields() {
    let mut transport = MockTransport::with_json(vec![json!({
        "data": {
            "content": [
                {
                    "patientId": 1001,
                    "medicalIdentifierCode": "OTHER-999",
                    "fullname": "Bệnh nhân khác"
                },
                {
                    "patientId": 2002,
                    "medicalIdentifierCode": "027148003240",
                    "fullname": "Nguyễn Văn An"
                }
            ]
        }
    })]);
    let spec = SearchSpec::default();
    let mut raw_seen = false;
    let mut raw_cb = |_: &Value| raw_seen = true;

    let resolved = block_on_ready(resolve_patient(
        &mut transport,
        "027148003240",
        &spec,
        Some(&mut raw_cb),
        None,
    ))
    .unwrap();

    assert!(raw_seen);
    assert_eq!(resolved.patient_id, json!(2002));
    assert_eq!(
        resolved.medical_identifier_code.as_deref(),
        Some("027148003240")
    );
    assert_eq!(resolved.fullname.as_deref(), Some("Nguyễn Văn An"));

    assert_eq!(transport.calls.len(), 1);
    let RecordedCall::Post { path, body } = &transport.calls[0] else {
        panic!("expected POST search");
    };
    assert_eq!(path, SEARCH_PATH);
    for &field in SEARCH_FIELDS {
        assert_eq!(body[field], json!("027148003240"));
    }
    assert_eq!(body["profileStatus"], json!("1"));
    assert_eq!(body["page"], json!(1));
    assert_eq!(body["size"], json!(20));
}

#[test]
fn resolve_patient_refuses_ambiguous_multi_match_unless_first_policy() {
    let dup_payload = json!({
        "items": [
            { "patientId": 11, "medicalIdentifierCode": "DUP1", "fullname": "A" },
            { "patientId": 12, "medicalIdentifierCode": "DUP1", "fullname": "B" }
        ]
    });

    // Skip (default) refuses ambiguous match with skipping=true
    let mut t_skip = MockTransport::with_json(vec![dup_payload.clone()]);
    let err_skip = block_on_ready(resolve_patient(
        &mut t_skip,
        "DUP1",
        &SearchSpec {
            multi_match: MultiMatchPolicy::Skip,
            ..SearchSpec::default()
        },
        None,
        None,
    ))
    .unwrap_err();
    match err_skip {
        HsskError::MultiMatch {
            candidates, msg, ..
        } => {
            assert_eq!(candidates.len(), 2);
            let m = msg.unwrap();
            assert_eq!(m.code, MessageCode::RowMultiMatch);
            assert_eq!(m.params.get("skipping"), Some(&json!(true)));
        }
        other => panic!("expected MultiMatch, got {other:?}"),
    }

    // Error refuses ambiguous match without skipping flag
    let mut t_err = MockTransport::with_json(vec![dup_payload.clone()]);
    let err_strict = block_on_ready(resolve_patient(
        &mut t_err,
        "DUP1",
        &SearchSpec {
            multi_match: MultiMatchPolicy::Error,
            ..SearchSpec::default()
        },
        None,
        None,
    ))
    .unwrap_err();
    match err_strict {
        HsskError::MultiMatch { msg, .. } => {
            let m = msg.unwrap();
            assert_eq!(m.code, MessageCode::RowMultiMatch);
            assert!(!m.params.contains_key("skipping"));
        }
        other => panic!("expected MultiMatch, got {other:?}"),
    }

    // First selects the first candidate
    let mut t_first = MockTransport::with_json(vec![dup_payload]);
    let chosen = block_on_ready(resolve_patient(
        &mut t_first,
        "DUP1",
        &SearchSpec {
            multi_match: MultiMatchPolicy::First,
            ..SearchSpec::default()
        },
        None,
        None,
    ))
    .unwrap();
    assert_eq!(chosen.patient_id, json!(11));
}

#[test]
fn resolve_patient_handles_not_found_and_drift_and_missing_patient_id() {
    // Empty located list -> PatientNotFound, NO drift
    let mut t_empty = MockTransport::with_json(vec![json!({ "content": [] })]);
    let mut drift_msg: Option<String> = None;
    let mut drift_cb = |d: &str| drift_msg = Some(d.to_string());
    let err = block_on_ready(resolve_patient(
        &mut t_empty,
        "MISSING",
        &SearchSpec::default(),
        None,
        Some(&mut drift_cb),
    ))
    .unwrap_err();
    assert!(matches!(err, HsskError::PatientNotFound { .. }));
    assert!(drift_msg.is_none());

    // Unrecognized non-empty response -> triggers drift callback
    let mut t_drift = MockTransport::with_json(vec![json!({ "unexpectedWrapper": 123 })]);
    let mut drift_msg2: Option<String> = None;
    let mut drift_cb2 = |d: &str| drift_msg2 = Some(d.to_string());
    let err2 = block_on_ready(resolve_patient(
        &mut t_drift,
        "MISSING",
        &SearchSpec::default(),
        None,
        Some(&mut drift_cb2),
    ))
    .unwrap_err();
    assert!(matches!(err2, HsskError::PatientNotFound { .. }));
    assert!(drift_msg2.is_some());

    // Candidate without patientId/id -> RowMatchNoPatientId
    let mut t_nopid = MockTransport::with_json(vec![json!({
        "content": [{ "medicalIdentifierCode": "X1", "fullname": "No ID" }]
    })]);
    let err3 = block_on_ready(resolve_patient(
        &mut t_nopid,
        "X1",
        &SearchSpec::default(),
        None,
        None,
    ))
    .unwrap_err();
    assert_eq!(
        err3.msg().map(|m| m.code),
        Some(MessageCode::RowMatchNoPatientId)
    );
}

#[test]
fn create_detail_update_delete_endpoints_over_mock_transport() {
    let mut transport = MockTransport::with_json(vec![
        json!({ "data": { "medicalRecordId": 55501 } }),
        json!({ "data": { "medicalRecordInfo": { "patientId": 77, "healthfacilitiesId": "27084" } } }),
        json!({ "medicalRecordId": 55501 }),
        json!({ "success": true }),
    ]);

    let (created_id, _) =
        block_on_ready(create_exam(&mut transport, &json!({ "test": 1 }))).unwrap();
    assert_eq!(created_id, Some(json!(55501)));

    let detail = block_on_ready(fetch_record_detail(&mut transport, &json!(55501))).unwrap();
    assert_eq!(detail["medicalRecordInfo"]["patientId"], json!(77));

    let (updated_id, _) = block_on_ready(update_record(
        &mut transport,
        &json!({ "medicalRecordId": 55501 }),
    ))
    .unwrap();
    assert_eq!(updated_id, Some(json!(55501)));

    let (deleted_id, _) = block_on_ready(delete_record(&mut transport, &json!(55501))).unwrap();
    assert_eq!(deleted_id, json!(55501));

    assert_eq!(
        transport.calls,
        vec![
            RecordedCall::Post {
                path: CREATE_PATH.to_string(),
                body: json!({ "test": 1 }),
            },
            RecordedCall::Get {
                path: format!("{DETAIL_PATH}/55501"),
            },
            RecordedCall::Post {
                path: UPDATE_PATH.to_string(),
                body: json!({ "medicalRecordId": 55501 }),
            },
            RecordedCall::PostEmpty {
                path: format!("{DELETE_PATH}/55501"),
            },
        ]
    );
}

#[test]
fn batch_runner_live_create_update_delete_with_sqlite_ledger_and_artifacts() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store = SqliteStore::open_in_memory().unwrap();
    let module = MedicalHistoryModule;
    let profile = ProfileData {
        display_name: "BS Test".to_string(),
        username: "test_27084_u".to_string(),
        healthfacilities_id: Some("27084".to_string()),
        captured_at: 0.0,
        ..Default::default()
    };

    // 1. Live Create over parity create_sample.xlsx:
    //    row 2 (2700020596A) -> Created, row 3 (027148003240) -> NoPatient, row 4 -> Invalid
    let create_mapping = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        None,
        module.schema(),
        "create",
    )
    .unwrap();
    let create_raw_rows = hssk_schema::excel::reader::read_rows::<fn(hssk_platform::events::Msg)>(
        &parity_dir().join("create_sample.xlsx"),
        &create_mapping,
        None,
    )
    .unwrap();
    let row2_dedup_key = create_raw_rows[0].dedup_key(&create_mapping);

    let mut create_op = module
        .make_batch_op_with_profile(
            BatchMode::Create,
            create_mapping.clone(),
            Some(profile.clone()),
        )
        .unwrap();

    let mut create_transport = MockTransport::with_json(vec![
        // Row 2 search + create
        json!({ "content": [{ "patientId": 372954972, "medicalIdentifierCode": "2700020596A", "fullname": "Bệnh nhân 1" }] }),
        json!({ "data": { "medicalRecordId": 9001 } }),
        // Row 3 search -> empty (NoPatient -> emits search_response_row_3.json)
        json!({ "content": [] }),
    ]);

    let opts = RunOptions {
        input_path: parity_dir().join("create_sample.xlsx"),
        mapping: create_mapping.clone(),
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: None,
        settings: settings.clone(),
        retry_pending: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };

    let outcome = block_on_ready(BatchRunner::run(
        create_op.as_mut(),
        module.schema(),
        &mut create_transport,
        &store,
        &opts,
        &Callbacks::default(),
    ))
    .unwrap();

    assert_eq!(outcome.summary.created(), 1);
    assert_eq!(outcome.summary.count(RowStatus::NoPatient), 1);
    assert_eq!(outcome.summary.count(RowStatus::Invalid), 1);
    assert!(outcome.has_results_xlsx);
    assert!(outcome.has_failed_rows_xlsx);
    assert!(outcome.run_dir.join("first_search_response.json").exists());
    assert!(outcome.run_dir.join("search_response_row_3.json").exists());
    assert_eq!(
        store.get_state("medical-history", &row2_dedup_key).unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store
            .lookup_record_id("medical-history", &row2_dedup_key)
            .unwrap()
            .as_deref(),
        Some("9001")
    );

    // 2. Live Update on update_sample.xlsx (uses detail fetch + update POST)
    let update_mapping = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        Some(module.default_update_overlay_yaml()),
        module.schema(),
        "update",
    )
    .unwrap();
    let mut update_op = module
        .make_batch_op_with_profile(BatchMode::Update, update_mapping.clone(), Some(profile))
        .unwrap();
    let mut update_transport = MockTransport::with_json(vec![
        json!({ "data": { "medicalRecordInfo": { "patientId": 372954972, "medicalIdentifierCode": "MIC_2", "doctorName": "BS Detail" } } }),
        json!({ "data": { "medicalRecordId": 388261169 } }),
    ]);
    let update_opts = RunOptions {
        input_path: parity_dir().join("update_sample.xlsx"),
        mapping: update_mapping,
        mode: ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed()),
        limit: Some(1),
        settings: settings.clone(),
        retry_pending: false,
        cancel: CancellationToken::new(),
        token_exp_unix: None,
    };
    let update_outcome = block_on_ready(BatchRunner::run(
        update_op.as_mut(),
        module.schema(),
        &mut update_transport,
        &store,
        &update_opts,
        &Callbacks::default(),
    ))
    .unwrap();
    assert_eq!(update_outcome.summary.updated(), 1);
    assert_eq!(update_outcome.summary.failed_count(), 0);

    // 3. Delete op prepare + execute directly
    let del_mapping = hssk_schema::mapping::filter_delete_mapping(
        &parse_mapping_for_schema(
            module.default_mapping_yaml(),
            Some(module.default_update_overlay_yaml()),
            module.schema(),
            "delete",
        )
        .unwrap(),
    )
    .unwrap();
    let mut del_op = module
        .make_batch_op(BatchMode::Delete, del_mapping)
        .unwrap();
    let mut del_transport = MockTransport::with_json(vec![
        json!({ "data": { "medicalRecordInfo": { "patientId": 42, "medicalIdentifierCode": "ID-42", "doctorName": "BS X" } } }),
        json!({ "ok": true }),
    ]);
    let mut values = BTreeMap::new();
    values.insert("medicalIdentifierCode".to_string(), json!("ID-42"));
    values.insert("medicalRecordId".to_string(), json!(777));
    let coerced = CoercedRow {
        row_index: 2,
        raw: IndexMap::new(),
        values,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    let prepared = block_on_ready(del_op.prepare_row(&coerced, &mut del_transport)).unwrap();
    assert_eq!(prepared.payload["action"], json!("delete"));
    assert_eq!(prepared.payload["medicalRecordId"], json!(777));
    let sent = block_on_ready(del_op.execute_send(&prepared, &mut del_transport)).unwrap();
    assert_eq!(sent.record_id, Some(json!(777)));
    assert_eq!(
        del_transport.calls[1],
        RecordedCall::PostEmpty {
            path: format!("{DELETE_PATH}/777"),
        }
    );
}

#[test]
fn create_op_isolates_api_error_and_propagates_auth_expired() {
    let module = MedicalHistoryModule;
    let create_mapping = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        None,
        module.schema(),
        "create",
    )
    .unwrap();
    let mut op = module
        .make_batch_op(BatchMode::Create, create_mapping)
        .unwrap();

    let mut values = BTreeMap::new();
    values.insert("medicalIdentifierCode".to_string(), json!("ID-1"));
    let coerced = CoercedRow {
        row_index: 2,
        raw: IndexMap::new(),
        values,
        errors: Vec::new(),
        warnings: Vec::new(),
    };

    let mut transport = MockTransport::with_replies(vec![
        MockReply::Err(HsskError::ApiError {
            message: "HTTP 500".to_string(),
            status: Some(500),
            body: None,
        }),
        MockReply::Err(HsskError::AuthExpired("token expired".to_string())),
    ]);

    let prep_failed = block_on_ready(op.prepare_row(&coerced, &mut transport)).unwrap();
    let early = prep_failed.early_outcome.expect("row-scoped failure");
    assert_eq!(early.status, RowStatus::Failed);
    assert_eq!(early.msgs[0].code, MessageCode::RowSearchFailed);

    let err = block_on_ready(op.prepare_row(&coerced, &mut transport)).unwrap_err();
    assert!(matches!(err, HsskError::AuthExpired(_)));
}

#[test]
fn medical_history_create_op_rejects_mismatched_facility_before_network() {
    let module = MedicalHistoryModule;
    let create_mapping = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        None,
        module.schema(),
        "create",
    )
    .unwrap();
    let profile = ProfileData {
        display_name: "BS Test".to_string(),
        username: "tyt_27084_user".to_string(),
        healthfacilities_id: Some("27084".to_string()),
        ..Default::default()
    };
    let mut op = module
        .make_batch_op_with_profile(BatchMode::Create, create_mapping, Some(profile))
        .unwrap();

    let mut values = BTreeMap::new();
    values.insert("medicalIdentifierCode".to_string(), json!("ID-1"));
    values.insert("healthfacilitiesId".to_string(), json!("99999"));
    let coerced = CoercedRow {
        row_index: 2,
        raw: IndexMap::new(),
        values,
        errors: Vec::new(),
        warnings: Vec::new(),
    };

    let mut transport = MockTransport::with_replies(vec![]);
    let prep = block_on_ready(op.prepare_row(&coerced, &mut transport)).unwrap();
    let early = prep.early_outcome.expect("mismatched row must fail early");
    assert_eq!(early.status, RowStatus::Invalid);
    assert_eq!(early.msgs[0].code, MessageCode::RowFacilityMismatch);
    assert_eq!(early.msgs[0].str_param("excel"), "99999");
    assert_eq!(early.msgs[0].str_param("account"), "27084");
    assert!(transport.calls.is_empty());
}
