use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Structured message codes mirroring `src/hssk/events.py` plus native API auth codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageCode {
    ReadingFile,
    RowsLoaded,
    RowsLimited,
    StopOnErrorBanner,
    ConfirmProceed,
    Cancelled,
    NothingToExecute,
    SavedResults,

    DryRunBanner,
    NoValidRows,
    RowWillSend,
    RowSkipped,
    RowError,

    PromptBrowserLogin,
    OpeningPortal,
    PortalOpened,
    BrowserLoginWaiting,
    TokenCaptured,

    AuthSigningIn,
    AuthOtpSent,
    AuthVerifyingOtp,
    AuthFetchingProfile,
    AuthLoggedIn,
    AuthProfileUnavailable,
    AuthLoggedOut,

    PrecheckTokenValid,
    PrecheckTokenExpiring,
    PrecheckTokenMissing,
    PrecheckTokenExpired,
    PrecheckDryRunOk,

    ErrorNetwork,
    ErrorAuthExpired,
    ErrorServerRejected,
    ErrorRateLimited,
    ErrorCircuitBreaker,
    ErrorExcelInvalid,
    ErrorInvalidRowsAbort,
    ErrorConfig,
    ErrorUnknown,
}

/// Structured user-facing message event with named parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Msg {
    pub code: MessageCode,
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
}

impl Msg {
    pub fn new(code: MessageCode) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
        }
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }

    pub fn str_param(&self, key: &str) -> &str {
        self.params.get(key).and_then(|v| v.as_str()).unwrap_or("")
    }

    pub fn num_param(&self, key: &str) -> String {
        match self.params.get(key) {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        }
    }
}

/// Action type stored in structured `LogEvent`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogAction {
    Create,
    Update,
    Delete,
    Validate,
}

impl fmt::Display for LogAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create => f.write_str("create"),
            Self::Update => f.write_str("update"),
            Self::Delete => f.write_str("delete"),
            Self::Validate => f.write_str("validate"),
        }
    }
}

/// Row execution outcome status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogStatus {
    Ok,
    Skipped,
    Error,
    DryRun,
}

/// Structured row-level event emitted during execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogEvent {
    pub action: LogAction,
    pub row: usize,
    pub sheet: String,
    pub status: LogStatus,
    pub code: Option<MessageCode>,
    pub detail: Option<String>,
    pub elapsed_ms: Option<u64>,
}

/// English fallback renderer matching `src/hssk/events.py:render_en`.
pub fn render_en(msg: &Msg) -> String {
    match msg.code {
        MessageCode::ReadingFile => format!("Reading {}...", msg.str_param("path")),
        MessageCode::RowsLoaded => format!("Loaded {} row(s).", msg.num_param("count")),
        MessageCode::RowsLimited => {
            format!("Limited to first {} row(s).", msg.num_param("limit"))
        }
        MessageCode::StopOnErrorBanner => {
            "Stop-on-error active: will abort on first error.".to_string()
        }
        MessageCode::ConfirmProceed => format!(
            "Proceed with {} on {} row(s)?",
            msg.str_param("action"),
            msg.num_param("count")
        ),
        MessageCode::Cancelled => "Cancelled by user.".to_string(),
        MessageCode::NothingToExecute => "Nothing to execute.".to_string(),
        MessageCode::SavedResults => format!("Saved results to {}.", msg.str_param("path")),

        MessageCode::DryRunBanner => {
            "DRY RUN — previewing payloads only, NO API requests will be sent.".to_string()
        }
        MessageCode::NoValidRows => "No valid rows to process.".to_string(),
        MessageCode::RowWillSend => {
            format!(
                "Row {}: would send {}.",
                msg.num_param("row"),
                msg.str_param("summary")
            )
        }
        MessageCode::RowSkipped => {
            format!(
                "Row {}: skipped ({}).",
                msg.num_param("row"),
                msg.str_param("reason")
            )
        }
        MessageCode::RowError => {
            format!(
                "Row {}: error ({}).",
                msg.num_param("row"),
                msg.str_param("detail")
            )
        }

        MessageCode::PromptBrowserLogin => {
            "Browser login requested; complete sign-in to capture token.".to_string()
        }
        MessageCode::OpeningPortal => format!("Opening {}...", msg.str_param("url")),
        MessageCode::PortalOpened => "Sign in on the portal and enter OTP if prompted.".to_string(),
        MessageCode::BrowserLoginWaiting => "Waiting for authentication completion...".to_string(),
        MessageCode::TokenCaptured => "Authentication token saved.".to_string(),

        MessageCode::AuthSigningIn => "Signing in...".to_string(),
        MessageCode::AuthOtpSent => format!(
            "OTP sent to {}. Please enter the verification code.",
            msg.str_param("phone")
        ),
        MessageCode::AuthVerifyingOtp => "Verifying OTP...".to_string(),
        MessageCode::AuthFetchingProfile => "Loading facility profile...".to_string(),
        MessageCode::AuthLoggedIn => format!("Signed in as {}.", msg.str_param("identity")),
        MessageCode::AuthProfileUnavailable => {
            "Signed in; facility profile is temporarily unavailable.".to_string()
        }
        MessageCode::AuthLoggedOut => "Signed out and local credentials cleared.".to_string(),

        MessageCode::PrecheckTokenValid => format!(
            "Session token is valid (~{} min remaining).",
            msg.num_param("minutes")
        ),
        MessageCode::PrecheckTokenExpiring => format!(
            "Session token expires soon (~{} min remaining).",
            msg.num_param("minutes")
        ),
        MessageCode::PrecheckTokenMissing => {
            "No saved authentication token found. Please sign in first.".to_string()
        }
        MessageCode::PrecheckTokenExpired => {
            "Saved authentication token has expired. Please sign in again.".to_string()
        }
        MessageCode::PrecheckDryRunOk => "Dry-run preview ready (no network requests).".to_string(),

        MessageCode::ErrorNetwork => {
            format!("Network error: {}", msg.str_param("detail"))
        }
        MessageCode::ErrorAuthExpired => {
            "Authentication token expired or rejected by server (401/403).".to_string()
        }
        MessageCode::ErrorServerRejected => {
            format!("Server rejected request: {}", msg.str_param("detail"))
        }
        MessageCode::ErrorRateLimited => {
            "Server rate-limiting requests (429). Wait before retrying.".to_string()
        }
        MessageCode::ErrorCircuitBreaker => format!(
            "Stopped after {} consecutive failures.",
            msg.num_param("count")
        ),
        MessageCode::ErrorExcelInvalid => {
            format!("Invalid Excel workbook: {}", msg.str_param("detail"))
        }
        MessageCode::ErrorInvalidRowsAbort => format!(
            "{} invalid row(s) found; aborting before network calls.",
            msg.num_param("count")
        ),
        MessageCode::ErrorConfig => {
            format!("Configuration error: {}", msg.str_param("detail"))
        }
        MessageCode::ErrorUnknown => format!("Unexpected error: {}", msg.str_param("detail")),
    }
}

/// Row-level execution status tokens matching `src/hssk/events.py` / `vi_messages_golden.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RowStatus {
    Created,
    Updated,
    Deleted,
    DryRunOk,
    SkippedAlready,
    Invalid,
    NoPatient,
    MultiMatch,
    Failed,
    AuthExpired,
    RateLimited,
}

/// English label for a [`RowStatus`], matching `tests/golden/vi_messages_golden.json`.
pub fn render_status_en(status: RowStatus) -> &'static str {
    match status {
        RowStatus::Created => "Created",
        RowStatus::Updated => "Updated",
        RowStatus::Deleted => "Deleted",
        RowStatus::DryRunOk => "Dry-run OK",
        RowStatus::SkippedAlready => "Skipped (already sent)",
        RowStatus::Invalid => "Invalid",
        RowStatus::NoPatient => "No patient found",
        RowStatus::MultiMatch => "Multiple matches",
        RowStatus::Failed => "Failed",
        RowStatus::AuthExpired => "Token expired",
        RowStatus::RateLimited => "Server busy",
    }
}

/// English log line renderer matching `src/hssk/events.py:render_log_en`.
pub fn render_log_en(ev: &LogEvent) -> String {
    let status = match ev.status {
        LogStatus::Ok => "OK",
        LogStatus::Skipped => "SKIPPED",
        LogStatus::Error => "ERROR",
        LogStatus::DryRun => "DRY-RUN",
    };
    let detail = ev
        .detail
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| format!(" - {s}"))
        .unwrap_or_default();
    format!("[{} row {}] {}{}", ev.sheet, ev.row, status, detail)
}
