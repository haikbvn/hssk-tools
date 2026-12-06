//! Generic paginated export runner with detail-fetch gating, cancellation, and ETA progress.
//!
//! Issues zero API calls unless [`ExportRunner::run`] is invoked by a concrete export workflow.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Local;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use nexa_platform::api::client::LogCallback;
use nexa_platform::api::transport::DynTransport;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
use nexa_platform::lock::RunLock;
use nexa_platform::storage::{RunRecord, StateStore};
use nexa_tabular::excel::export_writer::{ExportFormat, ExportWriter};
use nexa_tabular::schema::{ExportSource, FieldMeta};

/// Single summary item yielded by [`ExportJob::fetch_page`].
#[derive(Debug, Clone, Default)]
pub struct ExportItem {
    /// Record identifier passed to [`ExportJob::fetch_detail`] when `RequiresDetailFetch` is needed.
    pub record_id: Option<String>,
    /// Field values keyed by `field.id` or `field.api_path`.
    pub fields: BTreeMap<String, Value>,
}

/// One page returned by [`ExportJob::fetch_page`].
#[derive(Debug, Clone, Default)]
pub struct ExportPage {
    pub items: Vec<ExportItem>,
    pub total_count: Option<usize>,
    pub has_more: bool,
}

/// Progress snapshot emitted during paginated export.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportProgress {
    pub page: usize,
    pub processed: usize,
    pub total: Option<usize>,
    pub percent: Option<f64>,
    pub eta_seconds: Option<f64>,
}

/// Throughput and ETA estimator for paginated export jobs.
#[derive(Debug, Clone)]
pub struct ExportEta {
    started_at: Instant,
    processed: usize,
    total: Option<usize>,
}

impl ExportEta {
    pub fn new(total: Option<usize>) -> Self {
        Self::with_started_at(total, Instant::now())
    }

    pub fn with_started_at(total: Option<usize>, started_at: Instant) -> Self {
        Self {
            started_at,
            processed: 0,
            total,
        }
    }

    pub fn update(&mut self, processed: usize, total: Option<usize>) {
        self.processed = processed;
        if total.is_some() {
            self.total = total;
        }
    }

    pub fn processed(&self) -> usize {
        self.processed
    }

    pub fn total(&self) -> Option<usize> {
        self.total
    }

    /// Completion fraction in `[0.0, 1.0]`, or `None` when total is unknown.
    pub fn progress_ratio(&self) -> Option<f64> {
        let total = self.total?;
        if total == 0 {
            return Some(1.0);
        }
        Some((self.processed as f64 / total as f64).clamp(0.0, 1.0))
    }

    /// Completion percentage in `[0.0, 100.0]`, or `None` when total is unknown.
    pub fn percent(&self) -> Option<f64> {
        self.progress_ratio().map(|r| r * 100.0)
    }

    /// Observed rows/sec at a caller-supplied `elapsed` duration.
    pub fn rows_per_sec_at(&self, elapsed: Duration) -> f64 {
        let secs = elapsed.as_secs_f64();
        if secs <= 0.0 || self.processed == 0 {
            return 0.0;
        }
        (self.processed as f64) / secs
    }

    pub fn rows_per_sec(&self) -> f64 {
        self.rows_per_sec_at(self.started_at.elapsed())
    }

    /// Estimated remaining seconds at a caller-supplied `elapsed` duration.
    pub fn eta_seconds_at(&self, elapsed: Duration) -> Option<f64> {
        let total = self.total?;
        if self.processed >= total {
            return Some(0.0);
        }
        let rate = self.rows_per_sec_at(elapsed);
        if rate <= 0.0 {
            return None;
        }
        Some(((total - self.processed) as f64) / rate)
    }

    pub fn eta_seconds(&self) -> Option<f64> {
        self.eta_seconds_at(self.started_at.elapsed())
    }

    pub fn snapshot(&self, page: usize) -> ExportProgress {
        ExportProgress {
            page,
            processed: self.processed,
            total: self.total,
            percent: self.percent(),
            eta_seconds: self.eta_seconds(),
        }
    }
}

/// Paginated source contract implemented by concrete export workflows.
#[async_trait::async_trait]
pub trait ExportJob: Send {
    fn tool_id(&self) -> &'static str;
    fn workflow_id(&self) -> &'static str {
        ""
    }

    fn page_size(&self) -> usize {
        50
    }

    async fn fetch_page(
        &mut self,
        page: usize,
        page_size: usize,
        transport: DynTransport<'_>,
    ) -> Result<ExportPage, NexaError>;

    async fn fetch_detail(
        &mut self,
        item: &ExportItem,
        transport: DynTransport<'_>,
    ) -> Result<BTreeMap<String, Value>, NexaError>;
}

/// Return `true` only if at least one selected field requires a per-record detail API call.
pub fn requires_detail_fetch(fields: &[FieldMeta]) -> bool {
    fields
        .iter()
        .any(|f| f.export_source == ExportSource::RequiresDetailFetch)
}

pub type ExportProgressCallback = Arc<dyn Fn(ExportProgress) + Send + Sync>;

#[derive(Clone)]
pub struct ExportCallbacks {
    pub on_progress: ExportProgressCallback,
    pub on_log: LogCallback,
}

impl Default for ExportCallbacks {
    fn default() -> Self {
        Self {
            on_progress: Arc::new(|_| {}),
            on_log: Arc::new(|_| {}),
        }
    }
}

/// Configuration for [`ExportRunner::run`].
#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub out_path: PathBuf,
    pub format: ExportFormat,
    pub fields: Vec<FieldMeta>,
    pub language: Language,
    pub limit: Option<usize>,
    pub settings: AppSettings,
    pub cancel: CancellationToken,
}

/// Summary returned after an export job completes or is cancelled.
#[derive(Debug, Clone)]
pub struct ExportSummary {
    pub tool_id: String,
    pub workflow_id: String,
    pub out_path: PathBuf,
    pub exported_count: usize,
    pub total_count: Option<usize>,
    pub pages_fetched: usize,
    pub detail_fetches: usize,
    pub duration_ms: u64,
    pub aborted: bool,
    pub abort_reason: String,
}

/// Generic paginated exporter writing `.xlsx` / `.csv` via `ExportWriter`.
pub struct ExportRunner;

impl ExportRunner {
    pub async fn run(
        job: &mut dyn ExportJob,
        transport: DynTransport<'_>,
        store: Option<&dyn StateStore>,
        opts: &ExportOptions,
        callbacks: &ExportCallbacks,
    ) -> Result<ExportSummary, NexaError> {
        let tool_id = job.tool_id();
        let workflow_id = job.workflow_id();
        let _lock = RunLock::acquire_for_tool(&opts.settings, tool_id)?;

        let need_detail = requires_detail_fetch(&opts.fields);
        let page_size = job.page_size().max(1);

        let mut writer = ExportWriter::create(
            &opts.out_path,
            opts.format,
            opts.fields.clone(),
            opts.language,
        )?;

        let started_at = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let t0 = Instant::now();
        let mut eta = ExportEta::with_started_at(None, t0);

        let mut page = 1usize;
        let mut pages_fetched = 0usize;
        let mut detail_fetches = 0usize;
        let mut exported_count = 0usize;
        let mut aborted = false;
        let mut abort_reason = String::new();

        loop {
            if opts.cancel.is_cancelled() || transport.is_cancelled() {
                aborted = true;
                abort_reason = "cancelled by user".to_string();
                break;
            }
            if let Some(lim) = opts.limit
                && exported_count >= lim
            {
                break;
            }

            let page_res = match job.fetch_page(page, page_size, transport).await {
                Ok(p) => p,
                Err(NexaError::BatchCancelled) => {
                    aborted = true;
                    abort_reason = "cancelled by user".to_string();
                    break;
                }
                Err(err) => return Err(err),
            };
            pages_fetched += 1;

            let effective_total = match (opts.limit, page_res.total_count) {
                (Some(lim), Some(t)) => Some(t.min(lim)),
                (Some(lim), None) => Some(lim),
                (None, t) => t,
            };
            eta.update(exported_count, effective_total);

            if page_res.items.is_empty() {
                (callbacks.on_progress)(eta.snapshot(page));
                break;
            }

            for mut item in page_res.items {
                if let Some(lim) = opts.limit
                    && exported_count >= lim
                {
                    break;
                }
                if opts.cancel.is_cancelled() || transport.is_cancelled() {
                    aborted = true;
                    abort_reason = "cancelled by user".to_string();
                    break;
                }

                if need_detail {
                    match job.fetch_detail(&item, transport).await {
                        Ok(detail_map) => {
                            detail_fetches += 1;
                            for (k, v) in detail_map {
                                item.fields.insert(k, v);
                            }
                        }
                        Err(NexaError::BatchCancelled) => {
                            aborted = true;
                            abort_reason = "cancelled by user".to_string();
                            break;
                        }
                        Err(err) => return Err(err),
                    }
                }

                writer.write_row(&item.fields)?;
                exported_count += 1;
                eta.update(exported_count, effective_total);
                (callbacks.on_progress)(eta.snapshot(page));
            }

            if aborted || !page_res.has_more {
                break;
            }
            if let Some(lim) = opts.limit
                && exported_count >= lim
            {
                break;
            }

            page += 1;
        }

        let final_path = writer.finish()?;
        let duration_ms = t0.elapsed().as_millis() as u64;
        let finished_at = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();

        if let Some(store) = store {
            let run_id = format!(
                "{tool_id}-export-{}-{}",
                Local::now().format("%Y%m%d-%H%M%S-%3f"),
                exported_count
            );
            let has_xlsx = opts.format == ExportFormat::Xlsx && final_path.exists();
            let run_dir = final_path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let rec = RunRecord {
                id: run_id,
                tool_id: tool_id.to_string(),
                workflow_id: workflow_id.to_string(),
                kind: "export".to_string(),
                dry_run: false,
                started_at,
                finished_at: Some(finished_at),
                duration_ms: duration_ms as i64,
                total_rows: exported_count as i64,
                ok_count: exported_count as i64,
                failed_count: 0,
                skipped_count: 0,
                aborted,
                abort_reason: abort_reason.clone(),
                run_dir,
                has_results_xlsx: has_xlsx,
                has_failed_rows_xlsx: false,
            };
            store.record_run(&rec)?;
        }

        Ok(ExportSummary {
            tool_id: tool_id.to_string(),
            workflow_id: workflow_id.to_string(),
            out_path: final_path,
            exported_count,
            total_count: eta.total(),
            pages_fetched,
            detail_fetches,
            duration_ms,
            aborted,
            abort_reason,
        })
    }
}
