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

    fn apply_clear_error(&mut self) -> bool {
        self.last_error.take().is_some()
    }

    pub fn clear_error(&mut self, cx: &mut Context<Self>) {
        if self.apply_clear_error() {
            cx.notify();
        }
    }

    fn apply_tool_filter(&mut self, tool_id: Option<String>) {
        self.filter.tool_id = tool_id;
        self.filter.workflow_id = None;
    }

    pub fn set_tool_filter(&mut self, tool_id: Option<String>, cx: &mut Context<Self>) {
        self.apply_tool_filter(tool_id);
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

    fn begin_refresh(&mut self) -> u64 {
        self.refresh_gen = self.refresh_gen.wrapping_add(1);
        self.loading = true;
        self.last_error = None;
        self.refresh_gen
    }

    fn apply_refresh_result(
        &mut self,
        request_gen: u64,
        res: Result<Vec<RunHistoryEntry>, nexa_platform::errors::StorageError>,
    ) -> Option<HistoryEvent> {
        if self.refresh_gen != request_gen {
            return None;
        }
        self.loading = false;
        match res {
            Ok(entries) => {
                self.entries = entries;
                self.last_error = None;
                Some(HistoryEvent::Refreshed)
            }
            Err(err) => {
                let msg = err.to_string();
                self.last_error = Some(msg.clone());
                Some(HistoryEvent::Failed(msg))
            }
        }
    }

    /// Reload run history entries from SQLite on the background executor.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let request_gen = self.begin_refresh();
        cx.notify();

        let svc = self.service.clone();
        let query = self.filter.to_run_filter(200);

        spawn_tokio_once(
            self.tokio_rt.clone(),
            cx,
            async move { svc.list_runs_with_artifacts(&query) },
            move |this, res, cx| {
                if let Some(event) = this.apply_refresh_result(request_gen, res) {
                    cx.emit(event);
                    cx.notify();
                }
            },
        );
    }

    /// Open a run artifact file or run directory with the OS default handler.
    pub fn open_artifact(path: &Path) -> Result<(), String> {
        open::that_detached(path).map_err(|err| err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_platform::errors::StorageError;
    use nexa_platform::storage::{RunRecord, SqliteStore, StateStore};

    fn make_controller() -> (HistoryController, Arc<SqliteStore>, HistoryService) {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let service = HistoryService::new(store.clone());
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let ctrl = HistoryController::new(service.clone(), rt);
        (ctrl, store, service)
    }

    fn sample_run(id: &str, tool_id: &str, workflow_id: &str, dry_run: bool) -> RunRecord {
        RunRecord {
            id: id.into(),
            tool_id: tool_id.into(),
            workflow_id: workflow_id.into(),
            kind: "create".into(),
            dry_run,
            started_at: "2026-12-07T10:00:00".into(),
            finished_at: Some("2026-12-07T10:00:05".into()),
            duration_ms: 5000,
            total_rows: 10,
            ok_count: 9,
            failed_count: 1,
            skipped_count: 0,
            aborted: false,
            abort_reason: String::new(),
            run_dir: format!("/tmp/runs/{id}"),
            has_results_xlsx: true,
            has_failed_rows_xlsx: true,
        }
    }

    #[test]
    fn filter_state_to_run_filter_maps_all_fields_and_limit() {
        let filter = HistoryFilterState {
            tool_id: Some("hssk".into()),
            workflow_id: Some("health-checkup".into()),
            kind: Some("create".into()),
            dry_run: Some(true),
        };
        let run_filter = filter.to_run_filter(50);
        assert_eq!(
            run_filter,
            RunFilter {
                tool_id: Some("hssk".into()),
                workflow_id: Some("health-checkup".into()),
                kind: Some("create".into()),
                dry_run: Some(true),
                limit: Some(50),
                offset: None,
            }
        );
    }

    #[test]
    fn apply_tool_filter_resets_workflow_while_preserving_kind_and_dry_run() {
        let (mut ctrl, _, _) = make_controller();
        ctrl.filter.tool_id = Some("hssk".into());
        ctrl.filter.workflow_id = Some("health-checkup".into());
        ctrl.filter.kind = Some("delete".into());
        ctrl.filter.dry_run = Some(false);

        ctrl.apply_tool_filter(Some("other-tool".into()));
        assert_eq!(ctrl.filter().tool_id.as_deref(), Some("other-tool"));
        assert_eq!(ctrl.filter().workflow_id, None);
        assert_eq!(ctrl.filter().kind.as_deref(), Some("delete"));
        assert_eq!(ctrl.filter().dry_run, Some(false));
    }

    #[test]
    fn refresh_gen_filtering_rejects_stale_results_and_handles_ok_and_err() {
        let (mut ctrl, store, svc) = make_controller();
        store
            .record_run(&sample_run("run-1", "hssk", "health-checkup", true))
            .unwrap();
        let initial_entries = svc.list_runs_with_artifacts(&RunFilter::default()).unwrap();

        let gen1 = ctrl.begin_refresh();
        assert!(ctrl.is_loading());
        let gen2 = ctrl.begin_refresh();
        assert_ne!(gen1, gen2);
        assert!(ctrl.is_loading());

        // Stale Ok and stale Err must be ignored without clearing loading or mutating state.
        assert!(
            ctrl.apply_refresh_result(gen1, Ok(initial_entries.clone()))
                .is_none()
        );
        assert!(ctrl.is_loading());
        assert!(ctrl.entries().is_empty());

        assert!(
            ctrl.apply_refresh_result(gen1, Err(StorageError::InvalidState("stale".into())))
                .is_none()
        );
        assert!(ctrl.is_loading());
        assert!(ctrl.last_error().is_none());

        // Matching Err records last_error, clears loading, and returns Failed.
        let err_ev =
            ctrl.apply_refresh_result(gen2, Err(StorageError::InvalidState("sqlite busy".into())));
        assert!(matches!(
            err_ev,
            Some(HistoryEvent::Failed(ref msg)) if msg.contains("sqlite busy")
        ));
        assert!(!ctrl.is_loading());
        assert!(ctrl.last_error().is_some_and(|e| e.contains("sqlite busy")));

        // Matching Ok populates entries, clears loading and last_error, and returns Refreshed.
        let gen3 = ctrl.begin_refresh();
        assert!(ctrl.is_loading());
        assert!(ctrl.last_error().is_none());
        let ok_ev = ctrl.apply_refresh_result(gen3, Ok(initial_entries));
        assert!(matches!(ok_ev, Some(HistoryEvent::Refreshed)));
        assert!(!ctrl.is_loading());
        assert!(ctrl.last_error().is_none());
        assert_eq!(ctrl.entries().len(), 1);
        assert_eq!(ctrl.entries()[0].record.id, "run-1");
    }

    #[test]
    fn clear_error_returns_true_only_when_error_was_present() {
        let (mut ctrl, _, _) = make_controller();
        assert!(!ctrl.apply_clear_error());

        ctrl.last_error = Some("disk full".into());
        assert!(ctrl.apply_clear_error());
        assert!(ctrl.last_error().is_none());
        assert!(!ctrl.apply_clear_error());
    }

    #[test]
    fn sqlite_history_service_queries_honor_tool_and_workflow_filters() {
        let (mut ctrl, store, svc) = make_controller();
        store
            .record_run(&sample_run("run-hssk-1", "hssk", "health-checkup", true))
            .unwrap();
        store
            .record_run(&sample_run("run-hssk-2", "hssk", "other-wf", false))
            .unwrap();
        store
            .record_run(&sample_run("run-other-1", "csv-tool", "convert", true))
            .unwrap();

        ctrl.apply_tool_filter(Some("hssk".into()));
        ctrl.filter.workflow_id = Some("health-checkup".into());
        let req_gen = ctrl.begin_refresh();
        let query = ctrl.filter().to_run_filter(200);
        let rows = svc.list_runs_with_artifacts(&query);
        let ev = ctrl.apply_refresh_result(req_gen, rows);

        assert!(matches!(ev, Some(HistoryEvent::Refreshed)));
        assert_eq!(ctrl.entries().len(), 1);
        assert_eq!(ctrl.entries()[0].record.id, "run-hssk-1");
        assert_eq!(ctrl.entries()[0].record.tool_id, "hssk");
        assert_eq!(ctrl.entries()[0].record.workflow_id, "health-checkup");
    }
}
