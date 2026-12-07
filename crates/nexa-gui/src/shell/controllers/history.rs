use std::path::Path;
use std::sync::Arc;

use gpui_kit::{Context, EventEmitter};
use nexa_app::{HistoryService, RunHistoryEntry};
use nexa_platform::storage::RunFilter;

use crate::shared::async_bridge::spawn_tokio_once;

/// Active filter selection for the cross-tool Run History view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilterState {
    pub tool_id: Option<String>,
    pub workflow_id: Option<String>,
    pub kind: Option<String>,
    pub dry_run: Option<bool>,
}

impl HistoryFilterState {
    pub fn to_run_filter(&self, limit: usize) -> RunFilter {
        RunFilter {
            tool_id: self.tool_id.clone(),
            workflow_id: self.workflow_id.clone(),
            kind: self.kind.clone(),
            dry_run: self.dry_run,
            limit: Some(limit),
            offset: None,
        }
    }
}

/// Events emitted by [`HistoryController`].
#[derive(Debug, Clone)]
pub enum HistoryEvent {
    Refreshed,
    Failed(String),
}

/// GPUI entity controller querying cross-tool SQLite WAL run history and opening artifact paths.
pub struct HistoryController {
    service: HistoryService,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    filter: HistoryFilterState,
    entries: Vec<RunHistoryEntry>,
    loading: bool,
    last_error: Option<String>,
    refresh_gen: u64,
}

impl EventEmitter<HistoryEvent> for HistoryController {}

#[allow(dead_code)]
impl HistoryController {
    pub fn new(service: HistoryService, tokio_rt: Arc<tokio::runtime::Runtime>) -> Self {
        Self {
            service,
            tokio_rt,
            filter: HistoryFilterState::default(),
            entries: Vec::new(),
            loading: false,
            last_error: None,
            refresh_gen: 0,
        }
    }

    pub fn filter(&self) -> &HistoryFilterState {
        &self.filter
    }

    pub fn entries(&self) -> &[RunHistoryEntry] {
        &self.entries
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn clear_error(&mut self, cx: &mut Context<Self>) {
        if self.last_error.take().is_some() {
            cx.notify();
        }
    }

    pub fn set_tool_filter(&mut self, tool_id: Option<String>, cx: &mut Context<Self>) {
        self.filter.tool_id = tool_id;
        self.filter.workflow_id = None;
        self.refresh(cx);
    }

    pub fn set_workflow_filter(&mut self, workflow_id: Option<String>, cx: &mut Context<Self>) {
        self.filter.workflow_id = workflow_id;
        self.refresh(cx);
    }

    pub fn set_kind_filter(&mut self, kind: Option<String>, cx: &mut Context<Self>) {
        self.filter.kind = kind;
        self.refresh(cx);
    }

    pub fn set_dry_run_filter(&mut self, dry_run: Option<bool>, cx: &mut Context<Self>) {
        self.filter.dry_run = dry_run;
        self.refresh(cx);
    }

    /// Reload run history entries from SQLite on the background executor.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_gen = self.refresh_gen.wrapping_add(1);
        let request_gen = self.refresh_gen;
        self.loading = true;
        self.last_error = None;
        cx.notify();

        let svc = self.service.clone();
        let query = self.filter.to_run_filter(200);

        spawn_tokio_once(
            self.tokio_rt.clone(),
            cx,
            async move { svc.list_runs_with_artifacts(&query) },
            move |this, res, cx| {
                if this.refresh_gen != request_gen {
                    return;
                }
                this.loading = false;
                match res {
                    Ok(entries) => {
                        this.entries = entries;
                        this.last_error = None;
                        cx.emit(HistoryEvent::Refreshed);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.last_error = Some(msg.clone());
                        cx.emit(HistoryEvent::Failed(msg));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Open a run artifact file or run directory with the OS default handler.
    pub fn open_artifact(path: &Path) -> Result<(), String> {
        open::that_detached(path).map_err(|err| err.to_string())
    }
}
