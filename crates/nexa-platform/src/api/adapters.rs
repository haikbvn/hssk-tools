//! Generic endpoint drift tracking for portal adapters.

use std::collections::HashSet;

use crate::events::{LogEvent, LogLevel, MessageCode};

/// Tracks endpoints that have already emitted a [`MessageCode::LogDrift`] warning so
/// each endpoint emits at most one drift warning per batch.
#[derive(Debug, Default)]
pub struct DriftTracker {
    seen_endpoints: HashSet<String>,
}

impl DriftTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return a warning [`LogEvent`] the first time `endpoint` reports drift, or `None` on repeats.
    pub fn record_if_new(&mut self, endpoint: &str, detail: &str) -> Option<LogEvent> {
        if self.seen_endpoints.insert(endpoint.to_string()) {
            Some(
                LogEvent::new(Some(MessageCode::LogDrift))
                    .with("endpoint", endpoint)
                    .with_detail(detail)
                    .with_level(LogLevel::Warning),
            )
        } else {
            None
        }
    }

    /// Emit a one-time [`MessageCode::LogDrift`] warning to `on_log` if `endpoint` has not
    /// been seen before.
    pub fn emit_once(&mut self, endpoint: &str, detail: &str, on_log: &dyn Fn(LogEvent)) {
        if let Some(ev) = self.record_if_new(endpoint, detail) {
            on_log(ev);
        }
    }
}
