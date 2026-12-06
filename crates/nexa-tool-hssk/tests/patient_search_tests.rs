//! Mock `ApiTransport` tests for `nexa_tool_hssk::patient`.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use serde_json::{Value, json};

use nexa_platform::api::transport::ApiTransport;
use nexa_platform::errors::NexaError;
use nexa_platform::events::MessageCode;
use nexa_tabular::mapping::{MultiMatchPolicy, SearchSpec};

use nexa_tool_hssk::patient::{SEARCH_FIELDS, SEARCH_PATH, resolve_patient};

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
    Post { path: String, body: Value },
}

struct MockTransport {
    replies: VecDeque<Value>,
    calls: Vec<RecordedCall>,
}

impl MockTransport {
    fn with_json(items: Vec<Value>) -> Self {
        Self {
            replies: items.into_iter().collect(),
            calls: Vec::new(),
        }
    }
}

#[async_trait::async_trait]
impl ApiTransport for MockTransport {
    async fn get_json(
        &mut self,
        _path: &str,
        _query: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        unreachable!("patient search uses POST only")
    }

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        self.calls.push(RecordedCall::Post {
            path: path.to_string(),
            body: body.clone(),
        });
        Ok(self
            .replies
            .pop_front()
            .expect("MockTransport ran out of stubbed replies"))
    }

    async fn put_json(&mut self, _path: &str, _body: &Value) -> Result<Value, NexaError> {
        unreachable!("patient search uses POST only")
    }

    async fn delete_json(&mut self, _path: &str) -> Result<Value, NexaError> {
        unreachable!("patient search uses POST only")
    }

    fn is_cancelled(&self) -> bool {
        false
    }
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
    let RecordedCall::Post { path, body } = &transport.calls[0];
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
        NexaError::MultiMatch {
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
        NexaError::MultiMatch { msg, .. } => {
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
    assert!(matches!(err, NexaError::PatientNotFound { .. }));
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
    assert!(matches!(err2, NexaError::PatientNotFound { .. }));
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
fn resolve_patient_rejects_unverified_singleton_with_conflicting_identifier() {
    let mut transport = MockTransport::with_json(vec![json!({
        "data": {
            "content": [{
                "patientId": 9999,
                "citizenIdentification": "999",
                "fullname": "Conflicting Patient"
            }]
        }
    })]);
    let err = block_on_ready(resolve_patient(
        &mut transport,
        "001",
        &SearchSpec::default(),
        None,
        None,
    ))
    .unwrap_err();
    match err {
        NexaError::UnverifiedPatientMatch { msg, .. } => {
            assert_eq!(
                msg.as_ref().map(|m| m.code),
                Some(MessageCode::RowUnverifiedPatient)
            );
        }
        other => panic!("expected UnverifiedPatientMatch, got {other:?}"),
    }
}

#[test]
fn resolve_patient_matches_exact_home_phone_number() {
    let mut transport = MockTransport::with_json(vec![json!({
        "data": {
            "content": [{
                "patientId": 4242,
                "homePhoneNumber": "0241234567",
                "fullname": "Home Phone Match"
            }]
        }
    })]);
    let resolved = block_on_ready(resolve_patient(
        &mut transport,
        "0241234567",
        &SearchSpec::default(),
        None,
        None,
    ))
    .unwrap();
    assert_eq!(resolved.patient_id, json!(4242));
    assert_eq!(resolved.fullname.as_deref(), Some("Home Phone Match"));
}

#[test]
fn resolve_patient_returns_patient_not_found_on_empty_list() {
    let mut transport = MockTransport::with_json(vec![json!({ "data": { "content": [] } })]);
    let err = block_on_ready(resolve_patient(
        &mut transport,
        "001",
        &SearchSpec::default(),
        None,
        None,
    ))
    .unwrap_err();
    assert!(matches!(err, NexaError::PatientNotFound { .. }));
}
