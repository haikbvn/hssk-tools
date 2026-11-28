use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::sync::{Mutex, Once};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{Settings, write_atomic};
use crate::errors::AuthError;

pub const KR_SERVICE: &str = "hssk-tools";
pub const KR_USER: &str = "token";

static KEYRING_INIT: Once = Once::new();

fn ensure_keyring_store_initialized() {
    KEYRING_INIT.call_once(|| {
        let _ = keyring::Entry::store_status();
    });
}

/// Stored authentication token payload.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenData {
    pub token: String,
    pub captured_at: f64,
    #[serde(default)]
    pub exp: Option<i64>,
}

impl fmt::Debug for TokenData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenData")
            .field("token", &mask(&self.token))
            .field("captured_at", &self.captured_at)
            .field("exp", &self.exp)
            .finish()
    }
}

impl TokenData {
    pub fn from_token(token: impl Into<String>, exp: Option<i64>) -> Self {
        let token = token.into();
        let captured_at = now_unix_f64();
        let resolved_exp = exp.or_else(|| decode_exp(&token));
        Self {
            token,
            captured_at,
            exp: resolved_exp,
        }
    }

    pub fn seconds_remaining(&self) -> Option<i64> {
        self.exp.map(|e| e - (now_unix_f64().floor() as i64))
    }

    pub fn is_valid(&self, skew_secs: i64) -> bool {
        match self.seconds_remaining() {
            None => true,
            Some(rem) => rem > skew_secs,
        }
    }
}

/// Mask a token for safe UI/log display (`<= 12` chars -> `***`, else `first6…last4`).
pub fn mask(token: &str) -> String {
    let char_count = token.chars().count();
    if char_count <= 12 {
        return "***".to_string();
    }
    let prefix: String = token.chars().take(6).collect();
    let suffix: String = token
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}…{suffix}")
}

/// Decode the `exp` claim from an unverified JWT payload segment (best-effort).
pub fn decode_exp(token: &str) -> Option<i64> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload_b64 = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() || payload_b64.is_empty() {
        return None;
    }

    let trimmed = payload_b64.trim_end_matches('=');
    let raw_bytes = URL_SAFE_NO_PAD.decode(trimmed).ok()?;
    let parsed: Value = serde_json::from_slice(&raw_bytes).ok()?;
    match parsed.get("exp")? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        _ => None,
    }
}

/// Abstract OS secret storage backend so unit tests never touch real keychains.
pub trait SecretStore: Send + Sync {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String>;
    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String>;
    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String>;
}

/// In-memory secret store for tests, supporting simulated backend failures.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: Mutex<HashMap<(String, String), String>>,
    fail_reads: Mutex<bool>,
    fail_writes: Mutex<bool>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_fail_reads(&self, fail: bool) {
        *self.fail_reads.lock().expect("lock fail_reads") = fail;
    }

    pub fn set_fail_writes(&self, fail: bool) {
        *self.fail_writes.lock().expect("lock fail_writes") = fail;
    }

    pub fn snapshot(&self, service: &str, user: &str) -> Option<String> {
        self.entries
            .lock()
            .expect("lock entries")
            .get(&(service.to_string(), user.to_string()))
            .cloned()
    }
}

impl SecretStore for InMemorySecretStore {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String> {
        if *self.fail_reads.lock().expect("lock fail_reads") {
            return Err("simulated secret store read failure".to_string());
        }
        Ok(self
            .entries
            .lock()
            .expect("lock entries")
            .get(&(service.to_string(), user.to_string()))
            .cloned())
    }

    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String> {
        if *self.fail_writes.lock().expect("lock fail_writes") {
            return Err("simulated secret store write failure".to_string());
        }
        self.entries
            .lock()
            .expect("lock entries")
            .insert((service.to_string(), user.to_string()), secret.to_string());
        Ok(())
    }

    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String> {
        if *self.fail_writes.lock().expect("lock fail_writes") {
            return Err("simulated secret store delete failure".to_string());
        }
        self.entries
            .lock()
            .expect("lock entries")
            .remove(&(service.to_string(), user.to_string()));
        Ok(())
    }
}

/// Production OS Keyring store backed by `keyring` + `keyring-core`.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsKeyringStore;

impl SecretStore for OsKeyringStore {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String> {
        ensure_keyring_store_initialized();

        #[cfg(target_os = "windows")]
        {
            let primary_mods = HashMap::from([("target", service)]);
            let candidates = [
                keyring_core::Entry::new_with_modifiers(service, user, &primary_mods),
                {
                    let legacy = format!("{user}@{service}");
                    let mods = HashMap::from([("target", legacy.as_str())]);
                    keyring_core::Entry::new_with_modifiers(service, user, &mods)
                },
                keyring_core::Entry::new(service, user),
            ];
            for entry_res in candidates {
                let entry = entry_res.map_err(|e| e.to_string())?;
                match entry.get_password() {
                    Ok(secret) => return Ok(Some(secret)),
                    Err(keyring_core::Error::NoEntry) => continue,
                    Err(err) => return Err(err.to_string()),
                }
            }
            Ok(None)
        }

        #[cfg(not(target_os = "windows"))]
        {
            let entry = keyring_core::Entry::new(service, user).map_err(|e| e.to_string())?;
            match entry.get_password() {
                Ok(secret) => Ok(Some(secret)),
                Err(keyring_core::Error::NoEntry) => Ok(None),
                Err(err) => Err(err.to_string()),
            }
        }
    }

    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String> {
        ensure_keyring_store_initialized();

        #[cfg(target_os = "windows")]
        let entry = {
            let mods = HashMap::from([("target", service)]);
            keyring_core::Entry::new_with_modifiers(service, user, &mods)
                .map_err(|e| e.to_string())?
        };
        #[cfg(not(target_os = "windows"))]
        let entry = keyring_core::Entry::new(service, user).map_err(|e| e.to_string())?;

        entry.set_password(secret).map_err(|e| e.to_string())
    }

    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String> {
        ensure_keyring_store_initialized();

        #[cfg(target_os = "windows")]
        {
            let primary_mods = HashMap::from([("target", service)]);
            let legacy = format!("{user}@{service}");
            let legacy_mods = HashMap::from([("target", legacy.as_str())]);
            for entry_res in [
                keyring_core::Entry::new_with_modifiers(service, user, &primary_mods),
                keyring_core::Entry::new_with_modifiers(service, user, &legacy_mods),
                keyring_core::Entry::new(service, user),
            ] {
                if let Ok(entry) = entry_res {
                    match entry.delete_credential() {
                        Ok(()) | Err(keyring_core::Error::NoEntry) => {}
                        Err(err) => return Err(err.to_string()),
                    }
                }
            }
            Ok(())
        }

        #[cfg(not(target_os = "windows"))]
        {
            let entry = keyring_core::Entry::new(service, user).map_err(|e| e.to_string())?;
            match entry.delete_credential() {
                Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
                Err(err) => Err(err.to_string()),
            }
        }
    }
}

/// High-level credential persistence manager with OS keyring primary storage,
/// `0o600` file fallback in `secrets_dir()` when keyring is unavailable, and legacy
/// `token.json` migration. Secrets are NEVER stored in SQLite.
pub struct TokenStore<'a, S: SecretStore> {
    settings: &'a Settings,
    store: S,
}

impl<'a> TokenStore<'a, OsKeyringStore> {
    pub fn os_default(settings: &'a Settings) -> Self {
        Self {
            settings,
            store: OsKeyringStore,
        }
    }
}

impl<'a, S: SecretStore> TokenStore<'a, S> {
    pub fn with_store(settings: &'a Settings, store: S) -> Self {
        Self { settings, store }
    }

    pub fn settings(&self) -> &Settings {
        self.settings
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// Persist a token to the secret store, falling back to `0o600` file only if keyring errors.
    /// Returns `AuthError::PersistenceFailed` if both keyring and fallback file fail.
    pub fn save_token(&self, data: &TokenData) -> Result<(), AuthError> {
        let payload = serde_json::to_string(data).map_err(|err| AuthError::PersistenceFailed {
            detail: err.to_string(),
        })?;

        match self.store.set_secret(KR_SERVICE, KR_USER, &payload) {
            Ok(()) => {
                // Remove any legacy plaintext token file once stored in OS keyring.
                if let Ok(file_path) = self.settings.token_file()
                    && file_path.exists()
                {
                    let _ = fs::remove_file(&file_path);
                }
                Ok(())
            }
            Err(kr_err) => {
                tracing::warn!(
                    error = %kr_err,
                    "keyring write failed; falling back to 0o600 token file"
                );
                let file_path =
                    self.settings
                        .token_file()
                        .map_err(|e| AuthError::PersistenceFailed {
                            detail: format!("keyring failed ({kr_err}); path error: {e}"),
                        })?;
                write_atomic(&file_path, payload.as_bytes(), true).map_err(|file_err| {
                    AuthError::PersistenceFailed {
                        detail: format!(
                            "keyring failed ({kr_err}); fallback file failed ({file_err})"
                        ),
                    }
                })?;
                Ok(())
            }
        }
    }

    /// Load token from OS secret store or legacy `token.json` (migrating to keyring if possible).
    pub fn load_token(&self) -> Option<TokenData> {
        match self.store.get_secret(KR_SERVICE, KR_USER) {
            Ok(Some(raw)) => {
                if let Ok(parsed) = serde_json::from_str::<TokenData>(&raw)
                    && !parsed.token.trim().is_empty()
                {
                    if let Ok(file_path) = self.settings.token_file()
                        && file_path.exists()
                    {
                        let _ = fs::remove_file(&file_path);
                    }
                    return Some(parsed);
                }
            }
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "keyring read failed; checking fallback token file");
            }
        }

        let file_path = self.settings.token_file().ok()?;
        let raw = fs::read_to_string(&file_path).ok()?;
        let parsed = serde_json::from_str::<TokenData>(&raw).ok()?;
        if parsed.token.trim().is_empty() {
            return None;
        }

        // Migrate legacy token file into OS keyring if keyring write succeeds.
        if self.store.set_secret(KR_SERVICE, KR_USER, &raw).is_ok() {
            let _ = fs::remove_file(&file_path);
        }

        Some(parsed)
    }

    /// Clear stored credentials from both secret store and any fallback/legacy file.
    pub fn clear_token(&self) -> Result<(), AuthError> {
        let kr_res = self.store.delete_secret(KR_SERVICE, KR_USER);
        let file_res = match self.settings.token_file() {
            Ok(path) => match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        };

        match (kr_res, file_res) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(e1), Err(e2)) => Err(AuthError::PersistenceFailed {
                detail: format!("keyring: {e1}; file: {e2}"),
            }),
            (Err(e), Ok(())) => Err(AuthError::PersistenceFailed { detail: e }),
            (Ok(()), Err(e)) => Err(AuthError::PersistenceFailed { detail: e }),
        }
    }
}

fn now_unix_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
