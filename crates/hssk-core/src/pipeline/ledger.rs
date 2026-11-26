//! Append-only JSONL ledger of processed rows for resumability and duplicate protection.
//!
//! Mirrors `src/hssk/pipeline/ledger.py`: keyed by escaped `(medicalIdentifierCode, examinationDate)`,
//! writing an `fsync`-flushed `pending` write-ahead marker before create and `recordId` after create.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::errors::HsskError;

fn now_unix_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn escape_key_part(part: Option<&str>) -> String {
    part.unwrap_or("").replace('\\', "\\\\").replace('|', "\\|")
}

fn is_truthy_pending(val: Option<&Value>) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Null) | None => false,
    }
}

/// Write-ahead + completion JSONL ledger guarding `hssk run` against duplicate creates.
#[derive(Debug, Clone)]
pub struct Ledger {
    path: PathBuf,
    done: HashMap<String, Option<Value>>,
    pending: HashSet<String>,
    pub corrupt_lines: usize,
}

impl Ledger {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            done: HashMap::new(),
            pending: HashSet::new(),
            corrupt_lines: 0,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Build the collision-safe composite key `<escaped_id>|<escaped_exam_date>`.
    pub fn make_key(identifier: Option<&str>, exam_date: Option<&str>) -> String {
        format!(
            "{}|{}",
            escape_key_part(identifier),
            escape_key_part(exam_date)
        )
    }

    /// Load an existing ledger JSONL file (or an empty ledger if `path` does not exist yet).
    pub fn load(path: &Path) -> Result<Self, HsskError> {
        let mut led = Self::new(path);
        if !path.exists() {
            return Ok(led);
        }

        let content = fs::read_to_string(path)?;
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let rec: Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(_) => {
                    led.corrupt_lines += 1;
                    continue;
                }
            };
            let Some(obj) = rec.as_object() else {
                continue;
            };
            let Some(key) = obj.get("key").and_then(Value::as_str) else {
                continue;
            };
            if is_truthy_pending(obj.get("pending")) {
                led.pending.insert(key.to_string());
            } else {
                let rid = obj.get("recordId").filter(|v| !v.is_null()).cloned();
                led.done.insert(key.to_string(), rid);
            }
        }

        Ok(led)
    }

    pub fn done(&self, key: &str) -> bool {
        self.done.contains_key(key)
    }

    /// True when a previous run wrote a write-ahead `pending` marker without confirming completion.
    pub fn pending(&self, key: &str) -> bool {
        self.pending.contains(key) && !self.done.contains_key(key)
    }

    pub fn has_pending(&self) -> bool {
        self.pending.iter().any(|k| !self.done.contains_key(k))
    }

    pub fn record_id(&self, key: &str) -> Option<&Value> {
        self.done.get(key).and_then(|v| v.as_ref())
    }

    pub fn len(&self) -> usize {
        self.done.len()
    }

    pub fn is_empty(&self) -> bool {
        self.done.is_empty()
    }

    fn append(&self, rec: &Value) -> Result<(), HsskError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let line = serde_json::to_string(rec)?;
        writeln!(file, "{line}")?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    }

    /// Persist a write-ahead `pending` marker to disk (`flush` + `sync_all`) before create.
    pub fn mark_pending(&mut self, key: &str) -> Result<(), HsskError> {
        self.pending.insert(key.to_string());
        let rec = json!({
            "key": key,
            "pending": true,
            "ts": now_unix_f64(),
        });
        self.append(&rec)
    }

    /// Persist a confirmed completion marker to disk (`flush` + `sync_all`) after create.
    pub fn mark_done(&mut self, key: &str, record_id: Option<Value>) -> Result<(), HsskError> {
        let clean_rid = record_id.filter(|v| !v.is_null());
        self.done.insert(key.to_string(), clean_rid.clone());
        let rec = json!({
            "key": key,
            "recordId": clean_rid.unwrap_or(Value::Null),
            "ts": now_unix_f64(),
        });
        self.append(&rec)
    }

    /// Clear in-memory state and delete the ledger file if it exists.
    pub fn reset(&mut self) -> Result<(), HsskError> {
        self.done.clear();
        self.pending.clear();
        self.corrupt_lines = 0;
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}
