use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::errors::HsskError;

pub const APP_NAME: &str = "hssk-tools";
pub const DEFAULT_BASE_URL: &str = "https://api.hososuckhoe.com.vn";
pub const DEFAULT_LOGIN_URL: &str = "https://hososuckhoe.com.vn";

pub const EXAMPLE_MAPPING_YAML: &str = include_str!("../../../config/mapping.example.yaml");
pub const EXAMPLE_UPDATE_MAPPING_YAML: &str =
    include_str!("../../../config/mapping.update.example.yaml");

/// HTTP header profile for authentication requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthHeaderProfile {
    /// Clean native client headers (`User-Agent: hssk-tools/<version>`).
    #[default]
    Native,
    /// Browser-shaped fallback headers enabled via `HSSK_AUTH_HEADER_PROFILE=browser`.
    Browser,
}

impl AuthHeaderProfile {
    pub fn from_env_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "browser" => Self::Browser,
            _ => Self::Native,
        }
    }
}

/// Application configuration matching `src/hssk/config.py`.
#[derive(Debug, Clone)]
pub struct Settings {
    pub base_url: String,
    pub login_url: String,
    pub request_delay: f64,
    pub jitter: f64,
    pub max_retries: u32,
    pub backoff_base: f64,
    pub backoff_cap: f64,
    pub circuit_breaker_threshold: usize,
    pub connect_timeout: f64,
    pub read_timeout: f64,
    pub token_exp_skew: i64,
    pub output_retention_days: u64,
    pub auth_header_profile: AuthHeaderProfile,
    pub data_dir_override: Option<PathBuf>,
    pub config_dir_override: Option<PathBuf>,
    pub secrets_dir_override: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            login_url: DEFAULT_LOGIN_URL.to_string(),
            request_delay: 1.0,
            jitter: 0.3,
            max_retries: 4,
            backoff_base: 2.0,
            backoff_cap: 30.0,
            circuit_breaker_threshold: 5,
            connect_timeout: 10.0,
            read_timeout: 30.0,
            token_exp_skew: 120,
            output_retention_days: 90,
            auth_header_profile: AuthHeaderProfile::Native,
            data_dir_override: None,
            config_dir_override: None,
            secrets_dir_override: None,
        }
    }
}

impl Settings {
    /// Load settings from `.env` (if present) and `HSSK_*` environment variables.
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();
        let mut s = Self::default();

        if let Some(v) = env_non_empty("HSSK_BASE_URL") {
            s.base_url = v.trim_end_matches('/').to_string();
        }
        if let Some(v) = env_non_empty("HSSK_LOGIN_URL") {
            s.login_url = v.trim_end_matches('/').to_string();
        }
        if let Some(v) = env_parse::<f64>("HSSK_REQUEST_DELAY") {
            s.request_delay = v;
        }
        if let Some(v) = env_parse::<f64>("HSSK_JITTER") {
            s.jitter = v;
        }
        if let Some(v) = env_parse::<u32>("HSSK_MAX_RETRIES") {
            s.max_retries = v;
        }
        if let Some(v) = env_parse::<f64>("HSSK_BACKOFF_BASE") {
            s.backoff_base = v;
        }
        if let Some(v) = env_parse::<f64>("HSSK_BACKOFF_CAP") {
            s.backoff_cap = v;
        }
        if let Some(v) = env_parse::<usize>("HSSK_CIRCUIT_BREAKER_THRESHOLD") {
            s.circuit_breaker_threshold = v;
        }
        if let Some(v) = env_parse::<f64>("HSSK_CONNECT_TIMEOUT") {
            s.connect_timeout = v;
        }
        if let Some(v) = env_parse::<f64>("HSSK_READ_TIMEOUT") {
            s.read_timeout = v;
        }
        if let Some(v) = env_parse::<i64>("HSSK_TOKEN_EXP_SKEW") {
            s.token_exp_skew = v;
        }
        if let Some(v) = env_parse::<u64>("HSSK_OUTPUT_RETENTION_DAYS") {
            s.output_retention_days = v;
        }
        if let Some(v) = env_non_empty("HSSK_AUTH_HEADER_PROFILE") {
            s.auth_header_profile = AuthHeaderProfile::from_env_str(&v);
        }
        if let Some(v) = env_non_empty("HSSK_DATA_DIR") {
            s.data_dir_override = Some(PathBuf::from(v));
        }
        if let Some(v) = env_non_empty("HSSK_CONFIG_DIR") {
            s.config_dir_override = Some(PathBuf::from(v));
        }
        if let Some(v) = env_non_empty("HSSK_SECRETS_DIR") {
            s.secrets_dir_override = Some(PathBuf::from(v));
        }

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

    /// Resolve per-user data directory, matching Python `platformdirs.user_data_dir("hssk-tools")`.
    pub fn data_dir(&self) -> Result<PathBuf, HsskError> {
        if let Some(dir) = &self.data_dir_override {
            return Ok(dir.clone());
        }
        platform_user_data_dir()
    }

    /// Resolve per-user config directory, matching Python `platformdirs.user_config_dir("hssk-tools")`.
    pub fn config_dir(&self) -> Result<PathBuf, HsskError> {
        if let Some(dir) = &self.config_dir_override {
            return Ok(dir.clone());
        }
        platform_user_config_dir()
    }

    /// Pure getter for the secrets directory (`data_dir()/secrets` unless overridden).
    pub fn secrets_dir(&self) -> Result<PathBuf, HsskError> {
        if let Some(dir) = &self.secrets_dir_override {
            return Ok(dir.clone());
        }
        Ok(self.data_dir()?.join("secrets"))
    }

    /// Ensure the secrets directory exists with `0o700` permissions on Unix.
    pub fn ensure_secrets_dir(&self) -> Result<PathBuf, HsskError> {
        let dir = self.secrets_dir()?;
        fs::create_dir_all(&dir)?;
        set_dir_mode_0700(&dir)?;
        Ok(dir)
    }

    pub fn token_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.secrets_dir()?.join("token.json"))
    }

    pub fn profile_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.secrets_dir()?.join("profile.json"))
    }

    pub fn ledger_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.data_dir()?.join("ledger.jsonl"))
    }

    pub fn output_dir(&self) -> Result<PathBuf, HsskError> {
        Ok(self.data_dir()?.join("output"))
    }

    pub fn logs_dir(&self) -> Result<PathBuf, HsskError> {
        Ok(self.data_dir()?.join("logs"))
    }

    pub fn log_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.logs_dir()?.join("hssk.log"))
    }

    pub fn ui_settings_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.config_dir()?.join("ui-settings.json"))
    }

    pub fn mapping_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.config_dir()?.join("mapping.yaml"))
    }

    pub fn update_overlay_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.config_dir()?.join("mapping.update.yaml"))
    }

    pub fn ensure_mapping_file(&self) -> Result<PathBuf, HsskError> {
        ensure_seeded_file(self.mapping_file()?, EXAMPLE_MAPPING_YAML)
    }

    pub fn ensure_update_overlay_file(&self) -> Result<PathBuf, HsskError> {
        ensure_seeded_file(self.update_overlay_file()?, EXAMPLE_UPDATE_MAPPING_YAML)
    }

    pub fn gui_lock_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.data_dir()?.join("hssk-gui.lock"))
    }

    /// Cross-process batch lock guarding `ledger.jsonl` across GUI and CLI.
    pub fn run_lock_file(&self) -> Result<PathBuf, HsskError> {
        Ok(self.data_dir()?.join("hssk.lock"))
    }
}

fn ensure_seeded_file(target: PathBuf, contents: &str) -> Result<PathBuf, HsskError> {
    if !target.exists() {
        write_atomic(&target, contents.as_bytes(), false)?;
    }
    Ok(target)
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn env_parse<T: std::str::FromStr>(key: &str) -> Option<T> {
    env_non_empty(key)?.parse::<T>().ok()
}

fn platform_user_data_dir() -> Result<PathBuf, HsskError> {
    #[cfg(target_os = "macos")]
    {
        let base = dirs::data_dir().ok_or_else(|| {
            HsskError::Config("cannot determine macOS Application Support directory".into())
        })?;
        Ok(base.join(APP_NAME))
    }
    #[cfg(target_os = "windows")]
    {
        let base = dirs::data_local_dir()
            .ok_or_else(|| HsskError::Config("cannot determine Windows LOCALAPPDATA".into()))?;
        Ok(base.join(APP_NAME).join(APP_NAME))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let base = dirs::data_dir()
            .ok_or_else(|| HsskError::Config("cannot determine XDG data directory".into()))?;
        Ok(base.join(APP_NAME))
    }
}

fn platform_user_config_dir() -> Result<PathBuf, HsskError> {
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
            .ok_or_else(|| HsskError::Config("cannot determine XDG config directory".into()))?;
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
        .unwrap_or("hssk.tmp");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".{file_name}.{pid}.{nanos}.tmp"));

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
