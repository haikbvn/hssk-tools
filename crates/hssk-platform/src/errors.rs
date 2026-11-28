use serde_json::Value;
use thiserror::Error;

use crate::events::{Msg, render_en};

/// Typed errors raised by HSSK authentication and credential persistence.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AuthError {
    #[error("invalid credentials: {message}")]
    InvalidCredentials { message: String },

    #[error("OTP rejected: {message}")]
    OtpRejected { message: String },

    #[error("OTP expired: {message}")]
    OtpExpired { message: String },

    #[error("sign-in challenge failed: {message}")]
    ChallengeFailed { message: String },

    #[error("rate limited: {message}")]
    RateLimited {
        retry_after_secs: Option<u64>,
        message: String,
    },

    #[error("authentication request timed out")]
    Timeout,

    #[error("unexpected HTTP redirect ({status}) during authentication")]
    UnexpectedRedirect { status: u16 },

    #[error("unsupported token type: {got}")]
    UnsupportedTokenType { got: String },

    #[error("malformed authentication response: {detail}")]
    MalformedResponse { detail: String },

    #[error("refusing insecure non-HTTPS authentication endpoint: {url}")]
    InsecureEndpoint { url: String },

    #[error("network error during authentication: {detail}")]
    Network { detail: String },

    #[error("failed to persist credentials securely: {detail}")]
    PersistenceFailed { detail: String },

    #[error("authentication cancelled")]
    Cancelled,
}

/// Typed errors raised by the SQLite WAL state engine (`hssk-platform::storage`).
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("storage mutex poisoned")]
    LockPoisoned,

    #[error("invalid storage state: {0}")]
    InvalidState(String),
}

/// Typed errors raised when resolving per-module mapping profiles.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MappingResolveError {
    #[error("unknown module '{module_id}'")]
    UnknownModule { module_id: String },

    #[error("mapping file not found at {path}")]
    NotFound { path: String },

    #[error("invalid mapping for module '{module_id}': {detail}")]
    Invalid { module_id: String, detail: String },

    #[error("failed to read or write mapping for module '{module_id}': {detail}")]
    Io { module_id: String, detail: String },
}

/// Top-level error type shared across the HSSK workspace.
#[derive(Debug, Error)]
pub enum HsskError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("configuration error: {message}")]
    ConfigStructured { message: String, msg: Option<Msg> },

    #[error("{message}")]
    PayloadInvalid { message: String, msg: Msg },

    #[error("{0}")]
    AuthExpired(String),

    #[error("{message}")]
    ApiError {
        message: String,
        status: Option<u16>,
        body: Option<String>,
    },

    #[error("{0}")]
    RateLimited(String),

    #[error("cancelled by user")]
    BatchCancelled,

    #[error(
        "Another hssk operation is already running. Close the other window \
         (or wait for the current batch to finish) and try again."
    )]
    AlreadyRunning,

    #[error("{message}")]
    PatientNotFound { message: String, msg: Option<Msg> },

    #[error("{message}")]
    MultiMatch {
        message: String,
        candidates: Vec<Value>,
        msg: Option<Msg>,
    },

    #[error(transparent)]
    Auth(#[from] AuthError),

    #[error(transparent)]
    Storage(#[from] StorageError),

    #[error(transparent)]
    MappingResolve(#[from] MappingResolveError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("YAML error: {0}")]
    Yaml(String),

    #[error("spreadsheet error: {0}")]
    Excel(String),

    #[error("HTTP error: {0}")]
    Http(String),
}

impl HsskError {
    /// Construct a structured configuration error carrying a translatable [`Msg`].
    pub fn config_msg(msg: Msg) -> Self {
        let message = render_en(&msg);
        Self::ConfigStructured {
            message,
            msg: Some(msg),
        }
    }

    /// Return the attached translatable [`Msg`], if any.
    pub fn msg(&self) -> Option<&Msg> {
        match self {
            Self::ConfigStructured { msg, .. }
            | Self::PatientNotFound { msg, .. }
            | Self::MultiMatch { msg, .. } => msg.as_ref(),
            Self::PayloadInvalid { msg, .. } => Some(msg),
            _ => None,
        }
    }
}
