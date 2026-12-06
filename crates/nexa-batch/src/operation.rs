//! Generic batch operation contracts decoupling job orchestration from concrete tools.

use serde_json::Value;

use nexa_platform::api::transport::{ApiTransport, DynTransport};
use nexa_platform::errors::NexaError;
use nexa_platform::events::{LogEvent, Msg, RowStatus};
use nexa_tabular::excel::coerce;
use nexa_tabular::excel::reader::RawRow;

/// Coerced row produced by `nexa_tabular::excel::coerce`.
pub type CoercedRow = coerce::RowResult;

/// Offline [`ApiTransport`] stub for standalone/local batch operations that never issue HTTP requests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopTransport;

#[async_trait::async_trait]
impl ApiTransport for NoopTransport {
    async fn get_json(
        &mut self,
        _path: &str,
        _query: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        Err(NexaError::Config(
            "offline batch cannot issue HTTP requests".into(),
        ))
    }

    async fn post_json(&mut self, _path: &str, _body: &Value) -> Result<Value, NexaError> {
        Err(NexaError::Config(
            "offline batch cannot issue HTTP requests".into(),
        ))
    }

    async fn put_json(&mut self, _path: &str, _body: &Value) -> Result<Value, NexaError> {
        Err(NexaError::Config(
            "offline batch cannot issue HTTP requests".into(),
        ))
    }

    async fn delete_json(&mut self, _path: &str) -> Result<Value, NexaError> {
        Err(NexaError::Config(
            "offline batch cannot issue HTTP requests".into(),
        ))
    }

    async fn post_empty(&mut self, _path: &str) -> Result<Value, NexaError> {
        Err(NexaError::Config(
            "offline batch cannot issue HTTP requests".into(),
        ))
    }

    async fn post_multipart_text(
        &mut self,
        _path: &str,
        _fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        Err(NexaError::Config(
            "offline batch cannot issue HTTP requests".into(),
        ))
    }

    async fn post_multipart_text_once(
        &mut self,
        _path: &str,
        _fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        Err(NexaError::Config(
            "offline batch cannot issue HTTP requests".into(),
        ))
    }

    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Batch write mode supported by [`BatchOperation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchMode {
    Create,
    Update,
    Delete,
}

impl BatchMode {
    /// Stable lowercase kind string stored in `runs.kind` and `run_meta.json`.
    pub fn as_kind_str(&self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

/// Optional terminal row-level outcome returned directly by [`BatchOperation::prepare_row`]
/// when preparation hits a row-scoped skip or validation error (avoiding send & payload dump).
#[derive(Debug, Clone)]
pub struct EarlyOutcome {
    pub status: RowStatus,
    pub msgs: Vec<Msg>,
    pub warnings: Vec<Msg>,
}

/// Output of [`BatchOperation::prepare_row`] consumed by [`crate::runner::BatchRunner`].
#[derive(Debug, Clone)]
pub struct PreparedRow {
    pub row_index: usize,
    pub identifier: Option<String>,
    pub dedup_key: String,
    pub payload: Value,
    pub patient_id: Option<Value>,
    pub record_id: Option<Value>,
    pub who: String,
    pub warnings: Vec<Msg>,
    pub logs: Vec<LogEvent>,
    /// Optional auxiliary JSON files to write inside `run_dir` (e.g. search response dumps).
    pub artifacts: Vec<(String, Value)>,
    /// When `Some`, the runner emits this terminal row outcome without writing payloads or sending.
    pub early_outcome: Option<EarlyOutcome>,
}

impl PreparedRow {
    /// Construct a ready-to-send [`PreparedRow`] carrying `payload`.
    pub fn ready(
        row_index: usize,
        identifier: Option<String>,
        dedup_key: impl Into<String>,
        payload: Value,
    ) -> Self {
        Self {
            row_index,
            identifier,
            dedup_key: dedup_key.into(),
            payload,
            patient_id: None,
            record_id: None,
            who: String::new(),
            warnings: Vec::new(),
            logs: Vec::new(),
            artifacts: Vec::new(),
            early_outcome: None,
        }
    }

    /// Construct an early-terminal [`PreparedRow`] that skips dry-run payload dump and live send.
    pub fn early(
        row_index: usize,
        identifier: Option<String>,
        dedup_key: impl Into<String>,
        status: RowStatus,
        msgs: Vec<Msg>,
    ) -> Self {
        Self {
            row_index,
            identifier,
            dedup_key: dedup_key.into(),
            payload: Value::Null,
            patient_id: None,
            record_id: None,
            who: String::new(),
            warnings: Vec::new(),
            logs: Vec::new(),
            artifacts: Vec::new(),
            early_outcome: Some(EarlyOutcome {
                status,
                msgs,
                warnings: Vec::new(),
            }),
        }
    }

    pub fn with_patient_id(mut self, patient_id: Option<Value>) -> Self {
        self.patient_id = patient_id;
        self
    }

    pub fn with_record_id(mut self, record_id: Option<Value>) -> Self {
        self.record_id = record_id;
        self
    }

    pub fn with_who(mut self, who: impl Into<String>) -> Self {
        self.who = who.into();
        self
    }

    pub fn with_warnings(mut self, warnings: Vec<Msg>) -> Self {
        self.warnings = warnings;
        self
    }

    pub fn with_logs(mut self, logs: Vec<LogEvent>) -> Self {
        self.logs = logs;
        self
    }

    pub fn with_artifacts(mut self, artifacts: Vec<(String, Value)>) -> Self {
        self.artifacts = artifacts;
        self
    }
}

/// Result returned by [`BatchOperation::execute_send`] on confirmed API success.
#[derive(Debug, Clone, Default)]
pub struct SendOutcome {
    pub patient_id: Option<Value>,
    pub record_id: Option<Value>,
    pub who: Option<String>,
    pub warnings: Vec<Msg>,
    pub detail: Option<Value>,
    pub msgs: Vec<Msg>,
    pub logs: Vec<LogEvent>,
}

impl SendOutcome {
    /// Construct a minimal [`SendOutcome`] with an optional created/updated/deleted `record_id`.
    pub fn new(record_id: Option<Value>) -> Self {
        Self {
            record_id,
            ..Self::default()
        }
    }
}

/// Tool-agnostic operation contract executed by [`crate::runner::BatchRunner`].
#[async_trait::async_trait]
pub trait BatchOperation: Send {
    fn tool_id(&self) -> &'static str;
    fn workflow_id(&self) -> &'static str {
        ""
    }
    fn mode(&self) -> BatchMode;
    fn uses_ledger(&self) -> bool;
    fn dedup_key(&self, row: &RawRow) -> String;
    fn set_execution_mode(&mut self, _dry_run: bool) {}

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        transport: DynTransport<'_>,
    ) -> Result<PreparedRow, NexaError>;

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        transport: DynTransport<'_>,
    ) -> Result<SendOutcome, NexaError>;
}
