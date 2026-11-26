//! Lightweight result types for the batch pipeline (`src/hssk/pipeline/results.py`).

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::Value;

pub use crate::events::Status;
use crate::events::{Msg, render_en};

/// Stable `SCREAMING_SNAKE_CASE` wire/CSV token for a [`Status`].
pub fn status_token(status: Status) -> &'static str {
    match status {
        Status::Created => "CREATED",
        Status::Updated => "UPDATED",
        Status::Deleted => "DELETED",
        Status::DryRunOk => "DRY_RUN_OK",
        Status::SkippedAlready => "SKIPPED_ALREADY",
        Status::PendingVerify => "PENDING_VERIFY",
        Status::Invalid => "INVALID",
        Status::NoPatient => "NO_PATIENT",
        Status::MultiMatch => "MULTI_MATCH",
        Status::Failed => "FAILED",
        Status::AuthExpired => "AUTH_EXPIRED",
        Status::RateLimited => "RATE_LIMITED",
    }
}

/// Outcome recorded for a single processed Excel row.
#[derive(Debug, Clone, PartialEq)]
pub struct RowOutcome {
    pub row_index: usize,
    pub identifier: Option<String>,
    pub status: Status,
    pub patient_id: Option<Value>,
    pub record_id: Option<Value>,
    pub msgs: Vec<Msg>,
    pub warnings: Vec<Msg>,
    /// ISO-8601 local timestamp (`YYYY-MM-DDTHH:MM:SS`), stamped by the runner on emit.
    pub timestamp: String,
}

impl RowOutcome {
    pub fn new(row_index: usize, identifier: Option<String>, status: Status) -> Self {
        Self {
            row_index,
            identifier,
            status,
            patient_id: None,
            record_id: None,
            msgs: Vec::new(),
            warnings: Vec::new(),
            timestamp: String::new(),
        }
    }

    /// English rendering of `msgs`, joined by `"; "` for CLI output and written reports.
    pub fn message(&self) -> String {
        self.msgs
            .iter()
            .map(render_en)
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// English renderings of `warnings` for CLI output and written reports.
    pub fn warning_texts(&self) -> Vec<String> {
        self.warnings.iter().map(render_en).collect()
    }
}

/// Aggregate summary returned when a batch finishes or aborts.
#[derive(Debug, Clone)]
pub struct RunSummary {
    pub total: usize,
    pub counts: HashMap<Status, usize>,
    pub outcomes: Vec<RowOutcome>,
    pub run_dir: PathBuf,
    pub aborted: bool,
    pub abort_reason: String,
}

impl RunSummary {
    pub fn count(&self, status: Status) -> usize {
        self.counts.get(&status).copied().unwrap_or(0)
    }

    pub fn created(&self) -> usize {
        self.count(Status::Created)
    }

    pub fn updated(&self) -> usize {
        self.count(Status::Updated)
    }

    pub fn deleted(&self) -> usize {
        self.count(Status::Deleted)
    }

    pub fn failed(&self) -> usize {
        [
            Status::Failed,
            Status::NoPatient,
            Status::MultiMatch,
            Status::Invalid,
            Status::PendingVerify,
        ]
        .into_iter()
        .map(|s| self.count(s))
        .sum()
    }
}
