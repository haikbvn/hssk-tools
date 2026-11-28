//! Pluggable batch report sinks (`results.csv`, `results.xlsx`, `failed_rows.xlsx`,
//! `events.jsonl`, and `run_meta.json`).

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use rust_xlsxwriter::{Workbook, Worksheet};
use serde::Serialize;
use serde_json::Value;

use hssk_platform::errors::HsskError;
use hssk_platform::events::{MessageCode, RowStatus, render_status_en};
use hssk_schema::excel::failed_rows::{FailedRowEntry, write_failed_rows_in_dir};
use hssk_schema::excel::reader::RawRow;
use hssk_schema::mapping::MappingConfig;

use crate::operation::BatchMode;
use crate::runner::{RowResult, RunSummary, is_failed_status, status_token};

const COLUMNS: [&str; 8] = [
    "row",
    "identifier",
    "status",
    "patientId",
    "recordId",
    "message",
    "warnings",
    "timestamp",
];

/// Create and return a collision-safe `base/run-YYYYMMDD-HHMMSS[-dryrun]` directory.
pub fn new_run_dir(base: &Path, dry_run: bool) -> Result<PathBuf, HsskError> {
    fs::create_dir_all(base)?;
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let suffix = if dry_run { "-dryrun" } else { "" };
    let stem = format!("run-{stamp}{suffix}");
    let mut attempt = 1usize;
    loop {
        let name = if attempt == 1 {
            stem.clone()
        } else {
            format!("{stem}-{attempt}")
        };
        let candidate = base.join(&name);
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                attempt += 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// Extract a run identifier from `run_dir`'s directory name, falling back to `"run"`.
pub fn run_id_from_dir(run_dir: &Path) -> String {
    run_dir
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("run")
        .to_string()
}

/// Shared immutable context passed to every [`ReportSink`].
#[derive(Debug)]
pub struct ReportContext<'a> {
    pub module_id: &'a str,
    pub mode: BatchMode,
    pub dry_run: bool,
    pub run_id: &'a str,
    pub run_dir: &'a Path,
    pub started_at: &'a str,
    pub duration_ms: u64,
    pub summary: &'a RunSummary,
    pub results: &'a [RowResult],
    pub raw_rows: &'a [RawRow],
    pub mapping: &'a MappingConfig,
}

/// Output sink writing one report artifact for a completed or aborted batch.
pub trait ReportSink: Send + Sync {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), HsskError>;
}

/// Return the standard ordered set of report sinks for batch runs.
pub fn default_report_sinks() -> Vec<Box<dyn ReportSink>> {
    vec![
        Box::new(CsvReportSink),
        Box::new(XlsxReportSink),
        Box::new(FailedRowsSink),
        Box::new(EventLogSink),
        Box::new(RunMetaSink),
    ]
}

/// Ensure `ctx.run_dir` exists and fan out to every sink in `sinks`.
pub fn write_all_reports(
    ctx: &ReportContext<'_>,
    sinks: &[Box<dyn ReportSink>],
) -> Result<(), HsskError> {
    fs::create_dir_all(ctx.run_dir)?;
    for sink in sinks {
        sink.write(ctx)?;
    }
    Ok(())
}

/// Writes `<run_dir>/results.csv` with UTF-8 BOM and CRLF line endings.
#[derive(Debug, Default, Clone, Copy)]
pub struct CsvReportSink;

impl ReportSink for CsvReportSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), HsskError> {
        fs::create_dir_all(ctx.run_dir)?;
        let mut file = BufWriter::new(File::create(ctx.run_dir.join("results.csv"))?);
        file.write_all(b"\xEF\xBB\xBF")?;

        let mut wtr = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(file);
        wtr.write_record(COLUMNS).map_err(csv_to_io)?;

        for o in ctx.results {
            let row_str = o.row_index.to_string();
            let ident = o.identifier.as_deref().unwrap_or("");
            let status = status_token(o.status);
            let pid = scalar_string(o.patient_id.as_ref());
            let rid = scalar_string(o.record_id.as_ref());
            let msg = o.message();
            let warns = o.warning_texts().join("; ");
            wtr.write_record([
                row_str.as_str(),
                ident,
                status,
                pid.as_str(),
                rid.as_str(),
                msg.as_str(),
                warns.as_str(),
                o.timestamp.as_str(),
            ])
            .map_err(csv_to_io)?;
        }

        wtr.flush()?;
        Ok(())
    }
}

/// Writes `<run_dir>/results.xlsx` (`"Results"` worksheet).
#[derive(Debug, Default, Clone, Copy)]
pub struct XlsxReportSink;

impl ReportSink for XlsxReportSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), HsskError> {
        fs::create_dir_all(ctx.run_dir)?;
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Results").map_err(xlsx_err)?;

        for (c_idx, col) in COLUMNS.iter().enumerate() {
            ws.write_string(0, c_idx as u16, *col).map_err(xlsx_err)?;
        }

        for (idx, o) in ctx.results.iter().enumerate() {
            let r = (idx + 1) as u32;
            ws.write_number(r, 0, o.row_index as f64)
                .map_err(xlsx_err)?;
            ws.write_string(r, 1, o.identifier.as_deref().unwrap_or(""))
                .map_err(xlsx_err)?;
            ws.write_string(r, 2, status_token(o.status))
                .map_err(xlsx_err)?;
            write_xlsx_id_cell(ws, r, 3, o.patient_id.as_ref()).map_err(xlsx_err)?;
            write_xlsx_id_cell(ws, r, 4, o.record_id.as_ref()).map_err(xlsx_err)?;
            ws.write_string(r, 5, o.message()).map_err(xlsx_err)?;
            ws.write_string(r, 6, o.warning_texts().join("; "))
                .map_err(xlsx_err)?;
            ws.write_string(r, 7, o.timestamp.as_str())
                .map_err(xlsx_err)?;
        }

        wb.save(ctx.run_dir.join("results.xlsx"))
            .map_err(xlsx_err)?;
        Ok(())
    }
}

/// Writes `<run_dir>/failed_rows.xlsx` ONLY when `summary.failed_count() > 0`.
///
/// Uses `hssk_schema::excel::failed_rows` to preserve original Excel columns, raw cell
/// values, and a trailing `"Lỗi / Ghi chú"` diagnostic column.
#[derive(Debug, Default, Clone, Copy)]
pub struct FailedRowsSink;

impl ReportSink for FailedRowsSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), HsskError> {
        if ctx.summary.failed_count() == 0 {
            return Ok(());
        }

        let by_row_idx: HashMap<usize, &RawRow> =
            ctx.raw_rows.iter().map(|r| (r.row_index, r)).collect();

        let mut entries: Vec<FailedRowEntry<'_>> = Vec::new();
        for res in ctx.results {
            if !is_failed_status(res.status) {
                continue;
            }
            let Some(&raw_row) = by_row_idx.get(&res.row_index) else {
                continue;
            };
            let base_msg = res.message();
            let status_label = render_status_en(res.status);
            let mut diagnostic = if base_msg.is_empty() {
                status_label.to_string()
            } else {
                format!("[{status_label}] {base_msg}")
            };
            let warns = res.warning_texts().join("; ");
            if !warns.is_empty() {
                diagnostic.push_str(" | ");
                diagnostic.push_str(&warns);
            }
            entries.push(FailedRowEntry {
                raw_row,
                diagnostic,
            });
        }

        write_failed_rows_in_dir(ctx.run_dir, &entries)?;
        Ok(())
    }
}

#[derive(Serialize)]
struct EventCodeEntry<'a> {
    code: MessageCode,
    params: &'a BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventJsonlLine<'a> {
    row: usize,
    identifier: &'a str,
    status: &'static str,
    patient_id: Value,
    record_id: Value,
    message: String,
    warnings: String,
    timestamp: &'a str,
    codes: Vec<EventCodeEntry<'a>>,
}

/// Writes `<run_dir>/events.jsonl` (one compact JSON object per processed row).
#[derive(Debug, Default, Clone, Copy)]
pub struct EventLogSink;

impl ReportSink for EventLogSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), HsskError> {
        fs::create_dir_all(ctx.run_dir)?;
        let mut file = BufWriter::new(File::create(ctx.run_dir.join("events.jsonl"))?);
        for o in ctx.results {
            let codes = o
                .msgs
                .iter()
                .map(|m| EventCodeEntry {
                    code: m.code,
                    params: &m.params,
                    detail: m.detail.as_deref(),
                })
                .collect();
            let rec = EventJsonlLine {
                row: o.row_index,
                identifier: o.identifier.as_deref().unwrap_or(""),
                status: status_token(o.status),
                patient_id: json_or_empty(o.patient_id.as_ref()),
                record_id: json_or_empty(o.record_id.as_ref()),
                message: o.message(),
                warnings: o.warning_texts().join("; "),
                timestamp: o.timestamp.as_str(),
                codes,
            };
            serde_json::to_writer(&mut file, &rec)?;
            file.write_all(b"\n")?;
        }
        file.flush()?;
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunMetaPayload<'a> {
    run_id: &'a str,
    module_id: &'a str,
    kind: &'a str,
    dry_run: bool,
    started_at: &'a str,
    duration_ms: u64,
    total_rows: usize,
    ok_count: usize,
    failed_count: usize,
    skipped_count: usize,
    aborted: bool,
    abort_reason: &'a str,
    identifier_column: &'a str,
    counts: BTreeMap<String, usize>,
}

/// Writes `<run_dir>/run_meta.json` summarizing batch metadata and status counts.
#[derive(Debug, Default, Clone, Copy)]
pub struct RunMetaSink;

impl ReportSink for RunMetaSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), HsskError> {
        fs::create_dir_all(ctx.run_dir)?;
        let counts: BTreeMap<String, usize> = ctx
            .summary
            .counts
            .iter()
            .map(|(status, count)| (status_token(*status).to_string(), *count))
            .collect();

        let payload = RunMetaPayload {
            run_id: ctx.run_id,
            module_id: ctx.module_id,
            kind: ctx.mode.as_kind_str(),
            dry_run: ctx.dry_run,
            started_at: ctx.started_at,
            duration_ms: ctx.duration_ms,
            total_rows: ctx.summary.total,
            ok_count: ctx.summary.ok_count(),
            failed_count: ctx.summary.failed_count(),
            skipped_count: ctx.summary.skipped_count(),
            aborted: ctx.summary.aborted,
            abort_reason: &ctx.summary.abort_reason,
            identifier_column: &ctx.mapping.identifier.column,
            counts,
        };

        let text = serde_json::to_string_pretty(&payload)?;
        fs::write(ctx.run_dir.join("run_meta.json"), text.as_bytes())?;
        Ok(())
    }
}

fn scalar_string(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(other) => other.to_string(),
    }
}

fn json_or_empty(val: Option<&Value>) -> Value {
    match val {
        None | Some(Value::Null) => Value::String(String::new()),
        Some(v) => v.clone(),
    }
}

fn write_xlsx_id_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    val: Option<&Value>,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    match val {
        None | Some(Value::Null) => {
            ws.write_string(row, col, "")?;
        }
        Some(Value::Number(n)) => {
            if let Some(f) = n.as_f64() {
                ws.write_number(row, col, f)?;
            } else {
                ws.write_string(row, col, n.to_string())?;
            }
        }
        Some(Value::String(s)) => {
            ws.write_string(row, col, s)?;
        }
        Some(Value::Bool(b)) => {
            ws.write_boolean(row, col, *b)?;
        }
        Some(other) => {
            ws.write_string(row, col, other.to_string())?;
        }
    }
    Ok(())
}

fn csv_to_io(err: csv::Error) -> HsskError {
    HsskError::Io(io::Error::other(err.to_string()))
}

fn xlsx_err(err: rust_xlsxwriter::XlsxError) -> HsskError {
    HsskError::Excel(format!("Failed to write results.xlsx: {err}"))
}

// Re-export RowStatus for convenience in downstream report callers if needed.
#[allow(dead_code)]
fn _status_check(_s: RowStatus) {}
