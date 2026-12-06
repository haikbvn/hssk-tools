use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};

use regex::Regex;
use tracing_subscriber::EnvFilter;

use crate::config::AppSettings;
use crate::errors::NexaError;

pub const REDACTED: &str = "«redacted»";
const MAX_LOG_BYTES: u64 = 1_000_000;
const BACKUP_COUNT: usize = 3;

static LOG_INIT: OnceLock<()> = OnceLock::new();

static BEARER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Bearer\s+[A-Za-z0-9._-]+").expect("valid bearer regex"));
static JWT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}").expect("valid jwt regex")
});
static JSON_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)"(password|otp|access_token|refresh_token|token|phoneNumber|phone|captcha)"\s*:\s*"([^"\\]|\\.)*""#,
    )
    .expect("valid json secret regex")
});
static ESCAPED_JSON_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\\"(password|otp|access_token|refresh_token|token|phoneNumber|phone|captcha)\\"\s*:\s*\\"([^"\\]|\\[^"])*\\""#,
    )
    .expect("valid escaped json secret regex")
});
static KV_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(password|otp|access_token|refresh_token|token)\s*[=:]\s*([^\s,&"']+)"#)
        .expect("valid kv secret regex")
});
static PHONE_KV_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(phone|phoneNumber)\s*[=:]\s*([^\s,&"']+)"#).expect("valid phone kv regex")
});

/// Redact bearer tokens, JWTs, passwords, OTPs, phone numbers, and sensitive auth payload fields.
pub fn redact_secrets(input: &str) -> String {
    let step1 = BEARER_RE.replace_all(input, format!("Bearer {REDACTED}"));
    let step2 = JWT_RE.replace_all(&step1, REDACTED);
    let step3 = JSON_SECRET_RE.replace_all(&step2, |caps: &regex::Captures<'_>| {
        format!("\"{}\":\"{}\"", &caps[1], REDACTED)
    });
    let step3b = ESCAPED_JSON_SECRET_RE.replace_all(&step3, |caps: &regex::Captures<'_>| {
        format!("\\\"{}\\\":\\\"{}\\\"", &caps[1], REDACTED)
    });
    let step4 = KV_SECRET_RE.replace_all(&step3b, |caps: &regex::Captures<'_>| {
        format!("{}={}", &caps[1], REDACTED)
    });
    PHONE_KV_RE
        .replace_all(&step4, |caps: &regex::Captures<'_>| {
            format!("{}={}", &caps[1], REDACTED)
        })
        .into_owned()
}

struct RotatingState {
    path: PathBuf,
    file: Option<File>,
    written_bytes: u64,
    max_bytes: u64,
}

impl RotatingState {
    fn open(path: PathBuf, max_bytes: u64) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let existing_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self {
            path,
            file: Some(file),
            written_bytes: existing_len,
            max_bytes: max_bytes.max(1),
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file = None;
        for idx in (1..BACKUP_COUNT).rev() {
            let src = backup_path(&self.path, idx);
            let dst = backup_path(&self.path, idx + 1);
            if src.exists() {
                let _ = fs::rename(&src, &dst);
            }
        }
        let first_backup = backup_path(&self.path, 1);
        if self.path.exists() {
            let _ = fs::rename(&self.path, &first_backup);
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)?;
        self.file = Some(file);
        self.written_bytes = 0;
        Ok(())
    }
}

fn backup_path(base: &Path, idx: usize) -> PathBuf {
    PathBuf::from(format!("{}.{}", base.display(), idx))
}

/// Thread-safe rotating file sink that redacts every log line written through `tracing`.
pub struct RotatingRedactingWriter {
    inner: Mutex<RotatingState>,
}

impl RotatingRedactingWriter {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        Self::open_with_max_bytes(path, MAX_LOG_BYTES)
    }

    pub fn open_with_max_bytes(path: impl Into<PathBuf>, max_bytes: u64) -> io::Result<Self> {
        Ok(Self {
            inner: Mutex::new(RotatingState::open(path.into(), max_bytes)?),
        })
    }
}

impl Write for RotatingRedactingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self).flush()
    }
}

impl Write for &RotatingRedactingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        let sanitized = redact_secrets(&text);
        let bytes = sanitized.as_bytes();

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.written_bytes > 0
            && guard.written_bytes.saturating_add(bytes.len() as u64) > guard.max_bytes
        {
            guard.rotate()?;
        }
        if let Some(file) = guard.file.as_mut() {
            file.write_all(bytes)?;
            guard.written_bytes = guard.written_bytes.saturating_add(bytes.len() as u64);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(file) = guard.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }
}

/// Initialize global `tracing` subscriber writing redacted logs to `data_dir()/logs/nexa.log`.
/// Safe to call more than once; subsequent calls are no-ops.
pub fn init_logging(settings: &AppSettings) -> Result<(), NexaError> {
    if LOG_INIT.get().is_some() {
        return Ok(());
    }
    let log_path = settings.log_file()?;
    let writer = RotatingRedactingWriter::open(log_path)?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(
            "warn,nexa_platform=debug,nexa_sdk=debug,nexa_tabular=debug,nexa_batch=debug,nexa_tool_hssk=debug,nexa_app=debug,nexa_cli=debug,nexa_gui=debug,reqwest=warn,hyper=warn,hyper_util=warn,h2=warn,rustls=warn,tower=warn",
        )
    });

    let shared = SharedWriter(std::sync::Arc::new(writer));
    let _ = LOG_INIT.set(());
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(shared)
        .try_init();
    Ok(())
}

#[derive(Clone)]
struct SharedWriter(std::sync::Arc<RotatingRedactingWriter>);

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SharedWriter {
    type Writer = SharedWriterHandle;

    fn make_writer(&'a self) -> Self::Writer {
        SharedWriterHandle(self.0.clone())
    }
}

struct SharedWriterHandle(std::sync::Arc<RotatingRedactingWriter>);

impl Write for SharedWriterHandle {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}
