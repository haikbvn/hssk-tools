//! Per-run report generation: `results.csv`, `events.jsonl`, and `results.xlsx`.
//!
//! Mirrors `src/hssk/report.py` byte-for-byte on CSV (UTF-8 BOM + CRLF) and JSONL (`", "` / `": "`
//! separators, empty string for missing `patientId`/`recordId`, `codes` array), plus the
//! `"Results"` sheet in `results.xlsx`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use rust_xlsxwriter::{Workbook, Worksheet};
use serde::Serialize;
use serde_json::Value;

use crate::errors::HsskError;
use crate::events::MessageCode;
use crate::pipeline::results::{RowOutcome, status_token};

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

/// Create and return `base/run-YYYYMMDD-HHMMSS[-dryrun]` using the local clock.
pub fn new_run_dir(base: &Path, dry_run: bool) -> Result<PathBuf, HsskError> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let suffix = if dry_run { "-dryrun" } else { "" };
    let run_dir = base.join(format!("run-{stamp}{suffix}"));
    fs::create_dir_all(&run_dir)?;
    Ok(run_dir)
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

#[derive(Serialize)]
struct EventCodeEntry<'a> {
    code: MessageCode,
    params: &'a BTreeMap<String, Value>,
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

/// Single-line JSON formatter matching Python's `json.dumps(..., ensure_ascii=False)` spacing
/// (`", "` between elements/entries and `": "` after keys).
struct PythonCompactFormatter;

impl serde_json::ser::Formatter for PythonCompactFormatter {
    fn begin_array_value<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + Write,
    {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_key<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + Write,
    {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_value<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + Write,
    {
        writer.write_all(b": ")
    }
}

fn write_csv(run_dir: &Path, outcomes: &[RowOutcome]) -> Result<(), HsskError> {
    let mut file = BufWriter::new(File::create(run_dir.join("results.csv"))?);
    file.write_all(b"\xEF\xBB\xBF")?; // UTF-8 BOM matching Python encoding="utf-8-sig"

    let mut wtr = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(file);
    wtr.write_record(COLUMNS).map_err(csv_to_io)?;

    for o in outcomes {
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

fn write_events_jsonl(run_dir: &Path, outcomes: &[RowOutcome]) -> Result<(), HsskError> {
    let mut file = BufWriter::new(File::create(run_dir.join("events.jsonl"))?);
    for o in outcomes {
        let codes = o
            .msgs
            .iter()
            .map(|m| EventCodeEntry {
                code: m.code,
                params: &m.params,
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
        let mut ser = serde_json::Serializer::with_formatter(&mut file, PythonCompactFormatter);
        rec.serialize(&mut ser)?;
        file.write_all(b"\n")?;
    }
    file.flush()?;
    Ok(())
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

fn write_xlsx(run_dir: &Path, outcomes: &[RowOutcome]) -> Result<(), HsskError> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Results").map_err(xlsx_err)?;

    for (c_idx, col) in COLUMNS.iter().enumerate() {
        ws.write_string(0, c_idx as u16, *col).map_err(xlsx_err)?;
    }

    for (idx, o) in outcomes.iter().enumerate() {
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

    wb.save(run_dir.join("results.xlsx")).map_err(xlsx_err)?;
    Ok(())
}

fn csv_to_io(err: csv::Error) -> HsskError {
    HsskError::Io(io::Error::other(err.to_string()))
}

fn xlsx_err(err: rust_xlsxwriter::XlsxError) -> HsskError {
    HsskError::Config(format!("Failed to write results.xlsx: {err}"))
}

/// Write `results.csv`, `events.jsonl`, and `results.xlsx` inside `run_dir`.
pub fn write_report(
    run_dir: &Path,
    outcomes: &[RowOutcome],
    dry_run: bool,
) -> Result<PathBuf, HsskError> {
    let _ = dry_run;
    fs::create_dir_all(run_dir)?;
    write_csv(run_dir, outcomes)?;
    write_events_jsonl(run_dir, outcomes)?;
    write_xlsx(run_dir, outcomes)?;
    Ok(run_dir.to_path_buf())
}
