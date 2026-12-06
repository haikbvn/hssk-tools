use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Supported UI languages (Vietnamese primary default, English toggle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Vi,
    En,
}

impl Language {
    pub fn toggled(self) -> Self {
        match self {
            Self::Vi => Self::En,
            Self::En => Self::Vi,
        }
    }

    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "en" => Self::En,
            _ => Self::Vi,
        }
    }
}

/// Map of named event parameters carried by [`Msg`] and [`LogEvent`].
pub type EventParams = BTreeMap<String, Value>;

/// Typed event codes shared across all workspace crates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MessageCode {
    // -- per-row outcome messages (RowOutcome.msgs) --
    RowCreated,
    RowUpdated,
    RowDeleted,
    RowDryRun,
    RowAlreadyProcessed,
    RowPendingVerify,
    RowIdBlank,
    RowRecordIdBlank,
    RowCoerceError,
    RowFetchDetailFailed,
    RowSearchFailed,
    RowNoPatient,
    RowUnverifiedPatient,
    RowMultiMatch,
    RowMatchNoPatientId,
    RowUncertainOutcome,
    RowPayloadInvalid,
    RowFacilityMismatch,
    // -- per-cell coercion errors/warnings (RowResult.errors / .warnings) --
    CoerceCannotParse,
    CoerceMissingRequired,
    CoerceRange,
    CoerceDateBefore,
    // -- file-level structural errors --
    FileMissingColumns,
    FileDuplicateColumns,
    // -- log lines (Callbacks.on_log) --
    LogUnmappedColumns,
    LogFirstSearchSaved,
    LogRetry,
    LogNoRecordId,
    LogLedgerCorrupt,
    LogSearchSavedRow,
    LogTokenShort,
    LogDrift,
    // -- raw server/exception text with no translatable structure (detail shown verbatim) --
    Passthrough,
}

/// A translatable message: a stable code, formatting params, and optional passthrough detail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Msg {
    pub code: MessageCode,
    #[serde(default)]
    pub params: EventParams,
    #[serde(default)]
    pub detail: Option<String>,
}

impl Msg {
    pub fn new(code: MessageCode) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
            detail: None,
        }
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn str_param(&self, key: &str) -> &str {
        self.params.get(key).and_then(|v| v.as_str()).unwrap_or("")
    }

    pub fn num_param(&self, key: &str) -> String {
        param_scalar(self.params.get(key))
    }
}

/// Severity level for [`LogEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    #[default]
    Info,
    Warning,
}

/// A log line. `code = None` is a pure passthrough (`detail` shown as-is, untranslated).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogEvent {
    pub code: Option<MessageCode>,
    #[serde(default)]
    pub params: EventParams,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub level: LogLevel,
}

impl LogEvent {
    pub fn new(code: Option<MessageCode>) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
            detail: None,
            level: LogLevel::Info,
        }
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_level(mut self, level: LogLevel) -> Self {
        self.level = level;
        self
    }
}

/// Row-level execution status tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RowStatus {
    Created,
    Updated,
    Deleted,
    DryRunOk,
    SkippedAlready,
    PendingVerify,
    Invalid,
    NoPatient,
    MultiMatch,
    Failed,
    AuthExpired,
    RateLimited,
}

pub type Status = RowStatus;

/// English label for a [`RowStatus`], matching `tests/golden/vi_messages_golden.json`.
pub fn render_status_en(status: RowStatus) -> &'static str {
    match status {
        RowStatus::Created => "Created",
        RowStatus::Updated => "Updated",
        RowStatus::Deleted => "Deleted",
        RowStatus::DryRunOk => "Dry-run OK",
        RowStatus::SkippedAlready => "Skipped (already sent)",
        RowStatus::PendingVerify => "Needs verification",
        RowStatus::Invalid => "Invalid",
        RowStatus::NoPatient => "No patient found",
        RowStatus::MultiMatch => "Multiple matches",
        RowStatus::Failed => "Failed",
        RowStatus::AuthExpired => "Token expired",
        RowStatus::RateLimited => "Server busy",
    }
}

/// English renderer for [`Msg`].
pub fn render_en(msg: &Msg) -> String {
    render_en_parts(Some(msg.code), &msg.params, msg.detail.as_deref())
}

/// English log line renderer for [`LogEvent`].
pub fn render_log_en(ev: &LogEvent) -> String {
    render_en_parts(ev.code, &ev.params, ev.detail.as_deref())
}

/// Shared English renderer for [`Msg`] and [`LogEvent`] parts.
pub fn render_en_parts(
    code: Option<MessageCode>,
    params: &EventParams,
    detail: Option<&str>,
) -> String {
    let d = detail.unwrap_or("");
    let Some(c) = code else {
        return d.to_string();
    };

    match c {
        MessageCode::Passthrough => d.to_string(),
        MessageCode::RowCreated
        | MessageCode::RowUpdated
        | MessageCode::RowDeleted
        | MessageCode::RowDryRun => {
            let verb = match c {
                MessageCode::RowCreated => "created",
                MessageCode::RowUpdated => "updated",
                MessageCode::RowDeleted => "deleted",
                MessageCode::RowDryRun => "payload built (not sent)",
                _ => unreachable!(),
            };
            let mut base = verb.to_string();
            let who = param_scalar(params.get("who"));
            if !who.is_empty() {
                base = format!("{base} — {who}");
            }
            if is_truthy(params.get("no_record_id")) {
                base = format!("{base} (no record id returned)");
            }
            base
        }
        MessageCode::RowAlreadyProcessed => "already processed".to_string(),
        MessageCode::RowPendingVerify => {
            "a previous run was interrupted while sending this row — verify on the website \
             whether the record exists, then re-run with --retry-pending to send it"
                .to_string()
        }
        MessageCode::RowIdBlank => "identifier is blank".to_string(),
        MessageCode::RowRecordIdBlank => "medicalRecordId is blank".to_string(),
        MessageCode::RowCoerceError => format!("coercion error: {d}"),
        MessageCode::RowFetchDetailFailed => format!("fetch detail: {d}"),
        MessageCode::RowSearchFailed => format!("search: {d}"),
        MessageCode::RowNoPatient => {
            format!("no patient found for {}", param_scalar(params.get("query")))
        }
        MessageCode::RowUnverifiedPatient => format!(
            "search candidate(s) for {} did not match echoed identifiers",
            param_scalar(params.get("query"))
        ),
        MessageCode::RowMultiMatch => {
            let base = format!(
                "{} patients match {}",
                param_scalar(params.get("count")),
                param_scalar(params.get("query"))
            );
            if is_truthy(params.get("skipping")) {
                format!("{base}; skipping")
            } else {
                base
            }
        }
        MessageCode::RowMatchNoPatientId => format!(
            "match for {} has no patientId field",
            param_scalar(params.get("query"))
        ),
        MessageCode::RowUncertainOutcome => {
            if d.is_empty() {
                "send outcome uncertain — verify on the website whether the record exists before re-sending"
                    .to_string()
            } else {
                format!(
                    "send outcome uncertain ({d}) — verify on the website whether the record exists before re-sending"
                )
            }
        }
        MessageCode::RowPayloadInvalid => format!("payload failed validation: {d}"),
        MessageCode::RowFacilityMismatch => format!(
            "facility code in Excel ('{}') does not match signed-in account ('{}')",
            param_scalar(params.get("excel")),
            param_scalar(params.get("account")),
        ),
        MessageCode::CoerceCannotParse => format!(
            "{}: cannot parse {} as {} ({d})",
            param_scalar(params.get("col")),
            param_scalar(params.get("value")),
            param_scalar(params.get("type")),
        ),
        MessageCode::CoerceMissingRequired => {
            format!(
                "missing required column {}",
                param_scalar(params.get("col"))
            )
        }
        MessageCode::CoerceRange => format!(
            "{}={} outside expected range {}–{}",
            param_scalar(params.get("target")),
            param_scalar(params.get("value")),
            param_scalar(params.get("lo")),
            param_scalar(params.get("hi")),
        ),
        MessageCode::CoerceDateBefore => format!(
            "finishExaminationDate ({}) is before examinationDate ({})",
            param_scalar(params.get("finish")),
            param_scalar(params.get("start")),
        ),
        MessageCode::FileMissingColumns => format!(
            "Excel {} is missing mapped column(s): {}. Found headers: {}",
            param_scalar(params.get("name")),
            format_py_list(params.get("missing")),
            format_py_list(params.get("headers")),
        ),
        MessageCode::FileDuplicateColumns => format!(
            "Excel {} has duplicate mapped column header(s): {}. \
             Only the right-most copy would be read — rename or remove the duplicates.",
            param_scalar(params.get("name")),
            format_py_list(params.get("dups")),
        ),
        MessageCode::LogUnmappedColumns => format!(
            "ignoring {} unmapped Excel column(s): {}",
            param_scalar(params.get("n")),
            param_scalar(params.get("cols")),
        ),
        MessageCode::LogFirstSearchSaved => {
            "Logged first search response for inspection.".to_string()
        }
        MessageCode::LogRetry => format!(
            "retry in {}s (attempt {})",
            param_scalar(params.get("delay")),
            param_scalar(params.get("attempt")),
        ),
        MessageCode::LogNoRecordId => format!(
            "row {}: no record id in server response",
            param_scalar(params.get("row"))
        ),
        MessageCode::LogLedgerCorrupt => format!(
            "{} unreadable ledger line(s) — those rows may be re-sent",
            param_scalar(params.get("n"))
        ),
        MessageCode::LogSearchSavedRow => format!(
            "saved search response for row {} ({})",
            param_scalar(params.get("row")),
            param_scalar(params.get("filename")),
        ),
        MessageCode::LogTokenShort => format!(
            "token may expire before this batch finishes (~{} min needed, ~{} min left) \
             — consider logging in again first",
            param_scalar(params.get("needed")),
            param_scalar(params.get("left")),
        ),
        MessageCode::LogDrift => format!(
            "server response from {} was not recognised — the site's API may have changed; \
             dry-run and check the results before committing",
            param_scalar(params.get("endpoint")),
        ),
    }
}

/// Format a named parameter as a scalar string.
pub fn param_text(params: &EventParams, key: &str) -> String {
    param_scalar(params.get(key))
}

/// Format a named list parameter as comma-separated Python-quoted items (`'A', 'B'`).
pub fn param_joined_repr(params: &EventParams, key: &str) -> String {
    match params.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(s) => format_py_repr_str(s),
                other => param_scalar(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(Value::String(s)) => s.clone(),
        other => param_scalar(other),
    }
}

/// Return whether a named parameter is truthy under Python `bool()` semantics.
pub fn param_is_truthy(params: &EventParams, key: &str) -> bool {
    is_truthy(params.get(key))
}

fn param_scalar(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(Value::Array(_)) => format_py_list(val),
        Some(Value::Object(o)) => serde_json::to_string(o).unwrap_or_default(),
        Some(Value::Null) | None => String::new(),
    }
}

fn format_py_list(val: Option<&Value>) -> String {
    match val {
        Some(Value::Array(items)) => {
            let parts: Vec<String> = items
                .iter()
                .map(|item| match item {
                    Value::String(s) => format_py_repr_str(s),
                    other => param_scalar(Some(other)),
                })
                .collect();
            format!("[{}]", parts.join(", "))
        }
        Some(Value::String(s)) => s.clone(),
        other => param_scalar(other),
    }
}

/// Format a string using Python's `repr()` quoting rules for clean ASCII/UTF-8 column names.
pub fn format_py_repr_str(s: &str) -> String {
    if !s.contains('\'') {
        format!("'{}'", s.replace('\\', "\\\\"))
    } else if !s.contains('"') {
        format!("\"{}\"", s.replace('\\', "\\\\"))
    } else {
        format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

fn is_truthy(val: Option<&Value>) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Null) | None => false,
    }
}
