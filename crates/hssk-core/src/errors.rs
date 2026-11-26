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

/// Top-level error type for `hssk-core`.
#[derive(Debug, Error)]
pub enum HsskError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("configuration error: {message}")]
    ConfigStructured { message: String, msg: Option<Msg> },

    #[error("{message}")]
    PayloadInvalid { message: String, msg: Msg },

    #[error(transparent)]
    Auth(#[from] AuthError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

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
            Self::ConfigStructured { msg, .. } => msg.as_ref(),
            Self::PayloadInvalid { msg, .. } => Some(msg),
            _ => None,
        }
    }
}
