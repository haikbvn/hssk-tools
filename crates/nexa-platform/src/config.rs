use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::errors::NexaError;
use crate::http::HttpThrottleConfig;

pub const APP_NAME: &str = "nexa";
pub const APP_DISPLAY_NAME: &str = "Nexa";
pub const APP_BUNDLE_ID: &str = "com.haikbvn.nexa";

/// Portal-agnostic runtime configuration and directory layout for `Nexa`.
#[derive(Debug, Clone)]
pub struct AppSettings {
    pub output_retention_days: u64,
    pub data_dir_override: Option<PathBuf>,
    pub config_dir_override: Option<PathBuf>,
    pub secrets_dir_override: Option<PathBuf>,
    pub default_http: HttpThrottleConfig,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            output_retention_days: 90,
            data_dir_override: None,
            config_dir_override: None,
            secrets_dir_override: None,
            default_http: HttpThrottleConfig::default(),
        }
    }
}

/// Validate a single path segment (`tool_id`, `workflow_id`, `provider_id`, or secret key).
/// Rejects empty values, directory separators, colons, null bytes, and `.` / `..` traversal components.
pub fn validate_segment(label: &str, seg: &str) -> Result<(), NexaError> {
    if seg.is_empty()
        || seg.trim().is_empty()
        || seg.contains(['/', '\\', '\0', ':'])
        || seg == "."
        || seg == ".."
    {
        return Err(NexaError::Config(format!(
            "invalid {label} for path segment: '{seg}'"
        )));
    }
    Ok(())
}

impl AppSettings {
    /// Load settings from `.env` (if present) and `NEXA_*` environment variables.
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();
        let mut s = Self::default();

        if let Some(v) = env_parse::<u64>("NEXA_OUTPUT_RETENTION_DAYS") {
            s.output_retention_days = v;
        }
        if let Some(v) = env_non_empty("NEXA_DATA_DIR") {
            s.data_dir_override = Some(PathBuf::from(v));
        }
        if let Some(v) = env_non_empty("NEXA_CONFIG_DIR") {
            s.config_dir_override = Some(PathBuf::from(v));
        }
        if let Some(v) = env_non_empty("NEXA_SECRETS_DIR") {
            s.secrets_dir_override = Some(PathBuf::from(v));
        }
        s.default_http = HttpThrottleConfig::from_env_with_prefix("NEXA_HTTP", &s.default_http);

        s
    }

    /// Construct isolated settings rooted at explicit directories (ideal for tests).
    pub fn with_dirs(data_dir: impl Into<PathBuf>, config_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir_override: Some(data_dir.into()),
            config_dir_override: Some(config_dir.into()),
            ..Self::default()
        }
    }

    /// Resolve per-user data directory.
    pub fn data_dir(&self) -> Result<PathBuf, NexaError> {
        if let Some(dir) = &self.data_dir_override {
            return Ok(dir.clone());
        }
        platform_user_data_dir()
    }

    /// Resolve per-user config directory.
    pub fn config_dir(&self) -> Result<PathBuf, NexaError> {
        if let Some(dir) = &self.config_dir_override {
            return Ok(dir.clone());
        }
        platform_user_config_dir()
    }

    /// Pure getter for the secrets directory (`data_dir()/secrets` unless overridden).
    pub fn secrets_dir(&self) -> Result<PathBuf, NexaError> {
        if let Some(dir) = &self.secrets_dir_override {
            return Ok(dir.clone());
        }
        Ok(self.data_dir()?.join("secrets"))
    }

    /// Ensure the root secrets directory exists with `0o700` permissions on Unix.
    pub fn ensure_secrets_dir(&self) -> Result<PathBuf, NexaError> {
        let dir = self.secrets_dir()?;
        fs::create_dir_all(&dir)?;
        set_dir_mode_0700(&dir)?;
        Ok(dir)
    }

    /// Pure getter for `<secrets_dir>/<provider_id>`.
    pub fn provider_secrets_dir(&self, provider_id: &str) -> Result<PathBuf, NexaError> {
        validate_segment("provider_id", provider_id)?;
        Ok(self.secrets_dir()?.join(provider_id))
    }

    /// Ensure `<secrets_dir>/<provider_id>` exists with `0o700` permissions on Unix.
    pub fn ensure_provider_secrets_dir(&self, provider_id: &str) -> Result<PathBuf, NexaError> {
        self.ensure_secrets_dir()?;
        let dir = self.provider_secrets_dir(provider_id)?;
        fs::create_dir_all(&dir)?;
        set_dir_mode_0700(&dir)?;
        Ok(dir)
    }

    /// Path to the embedded SQLite WAL state database (`<data_dir>/nexa.db`).
    pub fn db_file(&self) -> Result<PathBuf, NexaError> {
        Ok(self.data_dir()?.join("nexa.db"))
    }

    pub fn output_dir(&self) -> Result<PathBuf, NexaError> {
        Ok(self.data_dir()?.join("output"))
    }

    /// Per-tool output directory (`<data_dir>/output/<tool_id>`).
    pub fn tool_output_dir(&self, tool_id: &str) -> Result<PathBuf, NexaError> {
        validate_segment("tool_id", tool_id)?;
        Ok(self.output_dir()?.join(tool_id))
    }

    pub fn logs_dir(&self) -> Result<PathBuf, NexaError> {
        Ok(self.data_dir()?.join("logs"))
    }

    pub fn log_file(&self) -> Result<PathBuf, NexaError> {
        Ok(self.logs_dir()?.join("nexa.log"))
    }

    pub fn ui_settings_file(&self) -> Result<PathBuf, NexaError> {
        Ok(self.config_dir()?.join("ui-settings.json"))
    }

    pub fn gui_lock_file(&self) -> Result<PathBuf, NexaError> {
        Ok(self.data_dir()?.join("nexa-gui.lock"))
    }

    /// Global cross-process run lock (`<data_dir>/nexa.lock`).
    pub fn run_lock_file(&self) -> Result<PathBuf, NexaError> {
        Ok(self.data_dir()?.join("nexa.lock"))
    }

    /// Per-tool cross-process run lock (`<data_dir>/locks/<tool_id>.lock`).
    pub fn tool_run_lock_file(&self, tool_id: &str) -> Result<PathBuf, NexaError> {
        validate_segment("tool_id", tool_id)?;
        Ok(self
            .data_dir()?
            .join("locks")
            .join(format!("{tool_id}.lock")))
    }

    /// Per-tool configuration directory (`<config_dir>/tools/<tool_id>`).
    pub fn tool_config_dir(&self, tool_id: &str) -> Result<PathBuf, NexaError> {
        validate_segment("tool_id", tool_id)?;
        Ok(self.config_dir()?.join("tools").join(tool_id))
    }

    /// Per-workflow configuration directory (`<config_dir>/tools/<tool_id>/<workflow_id>`).
    pub fn tool_workflow_config_dir(
        &self,
        tool_id: &str,
        workflow_id: &str,
    ) -> Result<PathBuf, NexaError> {
        validate_segment("tool_id", tool_id)?;
        validate_segment("workflow_id", workflow_id)?;
        Ok(self.tool_config_dir(tool_id)?.join(workflow_id))
    }
}

pub(crate) fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn env_parse<T: std::str::FromStr>(key: &str) -> Option<T> {
    env_non_empty(key)?.parse::<T>().ok()
}

fn platform_user_data_dir() -> Result<PathBuf, NexaError> {
    #[cfg(target_os = "macos")]
    {
        let base = dirs::data_dir().ok_or_else(|| {
            NexaError::Config("cannot determine macOS Application Support directory".into())
        })?;
        Ok(base.join(APP_NAME))
    }
    #[cfg(target_os = "windows")]
    {
        let base = dirs::data_local_dir()
            .ok_or_else(|| NexaError::Config("cannot determine Windows LOCALAPPDATA".into()))?;
        Ok(base.join(APP_NAME))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let base = dirs::data_dir()
            .ok_or_else(|| NexaError::Config("cannot determine XDG data directory".into()))?;
        Ok(base.join(APP_NAME))
    }
}

fn platform_user_config_dir() -> Result<PathBuf, NexaError> {
    #[cfg(target_os = "macos")]
    {
        platform_user_data_dir()
    }
    #[cfg(target_os = "windows")]
    {
        platform_user_data_dir()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let base = dirs::config_dir()
            .ok_or_else(|| NexaError::Config("cannot determine XDG config directory".into()))?;
        Ok(base.join(APP_NAME))
    }
}

#[cfg(unix)]
fn set_dir_mode_0700(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn set_dir_mode_0700(_dir: &Path) -> io::Result<()> {
    Ok(())
}

/// Atomically write `bytes` to `path` via a sibling temp file, applying `0o600` on Unix when requested.
pub fn write_atomic(path: &Path, bytes: &[u8], mode_0600: bool) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    fs::create_dir_all(parent)?;
    if mode_0600 {
        set_dir_mode_0700(parent)?;
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("nexa.tmp");
    static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".{file_name}.{pid}.{nanos}.{seq}.tmp"));

    let write_result = (|| -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if mode_0600 {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    fs::rename(&tmp_path, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp_path);
    })?;

    #[cfg(unix)]
    if mode_0600 {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }

    Ok(())
}
