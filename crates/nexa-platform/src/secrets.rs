use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use crate::config::{AppSettings, validate_segment, write_atomic};
use crate::errors::AuthError;

pub const KR_SERVICE: &str = "nexa";
const SECRET_ENVELOPE_VERSION: u8 = 1;

static KEYRING_INIT: Once = Once::new();
static LAST_SAVED_AT_MS: Mutex<u128> = Mutex::new(0);

#[derive(Serialize, Deserialize)]
struct SecretEnvelope<T> {
    _nexa_vault_v: u8,
    saved_at_ms: u128,
    data: T,
}

struct DecodedSecret<T> {
    value: T,
    saved_at_ms: u128,
    is_enveloped: bool,
}

fn next_saved_at_ms() -> u128 {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(1)
        .max(1);
    let mut last = LAST_SAVED_AT_MS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = now_ms.max(last.saturating_add(1));
    *last = next;
    next
}

fn fallback_file_mtime_ms(path: &Path) -> u128 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .filter(|&ms| ms > 0)
        .unwrap_or(1)
}

fn decode_secret<T: DeserializeOwned>(
    raw: &str,
    legacy_saved_at_ms: u128,
) -> Option<DecodedSecret<T>> {
    if let Ok(env) = serde_json::from_str::<SecretEnvelope<T>>(raw)
        && env._nexa_vault_v == SECRET_ENVELOPE_VERSION
    {
        return Some(DecodedSecret {
            value: env.data,
            saved_at_ms: env.saved_at_ms,
            is_enveloped: true,
        });
    }
    let value = serde_json::from_str::<T>(raw).ok()?;
    Some(DecodedSecret {
        value,
        saved_at_ms: legacy_saved_at_ms,
        is_enveloped: false,
    })
}

fn payload_for_migration(raw: &str, saved_at_ms: u128, is_enveloped: bool) -> String {
    if is_enveloped {
        return raw.to_string();
    }
    if let Ok(value) = serde_json::from_str::<Value>(raw) {
        let envelope = SecretEnvelope {
            _nexa_vault_v: SECRET_ENVELOPE_VERSION,
            saved_at_ms: saved_at_ms.max(1),
            data: value,
        };
        if let Ok(serialized) = serde_json::to_string(&envelope) {
            return serialized;
        }
    }
    raw.to_string()
}

fn ensure_keyring_store_initialized() {
    KEYRING_INIT.call_once(|| {
        let _ = keyring::Entry::store_status();
    });
}

/// Sign-in credentials with auto-zeroizing password and redacted `Debug`.
#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: Zeroizing<String>,
}

impl Credentials {
    pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            password: Zeroizing::new(password.into()),
        }
    }
}

impl Zeroize for Credentials {
    fn zeroize(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// One-time verification code stored in auto-zeroizing memory. Never strips leading zeros.
#[derive(Clone)]
pub struct OtpCode(Zeroizing<String>);

impl OtpCode {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(Zeroizing::new(raw.into()))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for OtpCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OtpCode(<redacted>)")
    }
}

impl Zeroize for OtpCode {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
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

/// Classified error returned by detailed [`SecretStore`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretStoreError {
    pub unavailable: bool,
    pub message: String,
}

impl SecretStoreError {
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            unavailable: true,
            message: message.into(),
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self {
            unavailable: false,
            message: message.into(),
        }
    }
}

impl fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SecretStoreError {}

/// Abstract OS secret storage backend so unit tests never touch real keychains.
pub trait SecretStore: Send + Sync {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String>;
    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String>;
    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String>;

    fn get_secret_detailed(
        &self,
        service: &str,
        user: &str,
    ) -> Result<Option<String>, SecretStoreError> {
        self.get_secret(service, user)
            .map_err(SecretStoreError::other)
    }

    fn delete_secret_detailed(&self, service: &str, user: &str) -> Result<(), SecretStoreError> {
        self.delete_secret(service, user)
            .map_err(SecretStoreError::other)
    }
}

impl<T: SecretStore + ?Sized> SecretStore for Arc<T> {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String> {
        (**self).get_secret(service, user)
    }

    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String> {
        (**self).set_secret(service, user, secret)
    }

    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String> {
        (**self).delete_secret(service, user)
    }

    fn get_secret_detailed(
        &self,
        service: &str,
        user: &str,
    ) -> Result<Option<String>, SecretStoreError> {
        (**self).get_secret_detailed(service, user)
    }

    fn delete_secret_detailed(&self, service: &str, user: &str) -> Result<(), SecretStoreError> {
        (**self).delete_secret_detailed(service, user)
    }
}

/// In-memory secret store for tests, supporting simulated backend failures.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: Mutex<HashMap<(String, String), String>>,
    fail_reads: Mutex<bool>,
    fail_writes: Mutex<bool>,
    unavailable: Mutex<bool>,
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

    pub fn set_unavailable(&self, unavailable: bool) {
        *self.unavailable.lock().expect("lock unavailable") = unavailable;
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
        self.get_secret_detailed(service, user)
            .map_err(|err| err.message)
    }

    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String> {
        if *self.unavailable.lock().expect("lock unavailable") {
            return Err("simulated secret store unavailable".to_string());
        }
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
        self.delete_secret_detailed(service, user)
            .map_err(|err| err.message)
    }

    fn get_secret_detailed(
        &self,
        service: &str,
        user: &str,
    ) -> Result<Option<String>, SecretStoreError> {
        if *self.unavailable.lock().expect("lock unavailable") {
            return Err(SecretStoreError::unavailable(
                "simulated secret store unavailable",
            ));
        }
        if *self.fail_reads.lock().expect("lock fail_reads") {
            return Err(SecretStoreError::other(
                "simulated secret store read failure",
            ));
        }
        Ok(self
            .entries
            .lock()
            .expect("lock entries")
            .get(&(service.to_string(), user.to_string()))
            .cloned())
    }

    fn delete_secret_detailed(&self, service: &str, user: &str) -> Result<(), SecretStoreError> {
        if *self.unavailable.lock().expect("lock unavailable") {
            return Err(SecretStoreError::unavailable(
                "simulated secret store unavailable",
            ));
        }
        if *self.fail_writes.lock().expect("lock fail_writes") {
            return Err(SecretStoreError::other(
                "simulated secret store delete failure",
            ));
        }
        self.entries
            .lock()
            .expect("lock entries")
            .remove(&(service.to_string(), user.to_string()));
        Ok(())
    }
}

#[cfg(target_os = "windows")]
const LEGACY_HSSK_KEYRING_USER: &str = "hssk:token";

#[cfg(target_os = "windows")]
fn windows_legacy_hssk_entries(
    service: &str,
    user: &str,
) -> [Result<keyring_core::Entry, keyring_core::Error>; 2] {
    let service_mods = HashMap::from([("target", service)]);
    let legacy = format!("{user}@{service}");
    let legacy_mods = HashMap::from([("target", legacy.as_str())]);
    [
        keyring_core::Entry::new_with_modifiers(service, user, &service_mods),
        keyring_core::Entry::new_with_modifiers(service, user, &legacy_mods),
    ]
}

fn classify_keyring_error(err: &keyring_core::Error) -> SecretStoreError {
    match err {
        keyring_core::Error::NoDefaultStore | keyring_core::Error::NotSupportedByStore(_) => {
            SecretStoreError::unavailable(err.to_string())
        }
        _ => SecretStoreError::other(err.to_string()),
    }
}

/// Secret store backend representing an unavailable OS keyring (e.g. when
/// `NEXA_DISABLE_OS_KEYRING` is enabled), forcing [`ProviderSecretVault`] to use
/// `0o600` fallback secret files under `<secrets_dir>/<provider_id>/`.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableSecretStore;

impl SecretStore for UnavailableSecretStore {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String> {
        self.get_secret_detailed(service, user)
            .map_err(|err| err.message)
    }

    fn set_secret(&self, _service: &str, _user: &str, _secret: &str) -> Result<(), String> {
        Err("OS keyring disabled via NEXA_DISABLE_OS_KEYRING".to_string())
    }

    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String> {
        self.delete_secret_detailed(service, user)
            .map_err(|err| err.message)
    }

    fn get_secret_detailed(
        &self,
        _service: &str,
        _user: &str,
    ) -> Result<Option<String>, SecretStoreError> {
        Err(SecretStoreError::unavailable(
            "OS keyring disabled via NEXA_DISABLE_OS_KEYRING",
        ))
    }

    fn delete_secret_detailed(&self, _service: &str, _user: &str) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::unavailable(
            "OS keyring disabled via NEXA_DISABLE_OS_KEYRING",
        ))
    }
}

fn is_os_keyring_disabled(raw: Option<&str>) -> bool {
    let Some(val) = raw else {
        return false;
    };
    let trimmed = val.trim();
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("yes")
}

/// Select the default secret store, returning [`UnavailableSecretStore`] when
/// `NEXA_DISABLE_OS_KEYRING` is set to `1`, `true`, or `yes` (case-insensitive).
pub fn default_secret_store() -> Arc<dyn SecretStore> {
    if is_os_keyring_disabled(std::env::var("NEXA_DISABLE_OS_KEYRING").ok().as_deref()) {
        Arc::new(UnavailableSecretStore)
    } else {
        Arc::new(OsKeyringStore)
    }
}

/// Production OS Keyring store backed by `keyring` + `keyring-core`.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsKeyringStore;

impl SecretStore for OsKeyringStore {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String> {
        self.get_secret_detailed(service, user)
            .map_err(|err| err.message)
    }

    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String> {
        ensure_keyring_store_initialized();

        let entry = keyring_core::Entry::new(service, user).map_err(|e| e.to_string())?;
        entry.set_password(secret).map_err(|e| e.to_string())?;

        #[cfg(target_os = "windows")]
        if user == LEGACY_HSSK_KEYRING_USER {
            for legacy_entry in windows_legacy_hssk_entries(service, user)
                .into_iter()
                .flatten()
            {
                let _ = legacy_entry.delete_credential();
            }
        }

        Ok(())
    }

    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String> {
        self.delete_secret_detailed(service, user)
            .map_err(|err| err.message)
    }

    fn get_secret_detailed(
        &self,
        service: &str,
        user: &str,
    ) -> Result<Option<String>, SecretStoreError> {
        ensure_keyring_store_initialized();

        let primary =
            keyring_core::Entry::new(service, user).map_err(|e| classify_keyring_error(&e))?;
        match primary.get_password() {
            Ok(secret) => return Ok(Some(secret)),
            Err(keyring_core::Error::NoEntry) => {}
            Err(err) => return Err(classify_keyring_error(&err)),
        }

        #[cfg(target_os = "windows")]
        if user == LEGACY_HSSK_KEYRING_USER {
            for entry_res in windows_legacy_hssk_entries(service, user) {
                let legacy_entry = entry_res.map_err(|e| classify_keyring_error(&e))?;
                match legacy_entry.get_password() {
                    Ok(secret) => {
                        if primary.set_password(&secret).is_ok() {
                            let _ = legacy_entry.delete_credential();
                        }
                        return Ok(Some(secret));
                    }
                    Err(keyring_core::Error::NoEntry) => continue,
                    Err(err) => return Err(classify_keyring_error(&err)),
                }
            }
        }

        Ok(None)
    }

    fn delete_secret_detailed(&self, service: &str, user: &str) -> Result<(), SecretStoreError> {
        ensure_keyring_store_initialized();

        let entry =
            keyring_core::Entry::new(service, user).map_err(|e| classify_keyring_error(&e))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => {}
            Err(err) => return Err(classify_keyring_error(&err)),
        }

        #[cfg(target_os = "windows")]
        if user == LEGACY_HSSK_KEYRING_USER {
            for entry_res in windows_legacy_hssk_entries(service, user) {
                let legacy_entry = entry_res.map_err(|e| classify_keyring_error(&e))?;
                match legacy_entry.delete_credential() {
                    Ok(()) | Err(keyring_core::Error::NoEntry) => {}
                    Err(err) => return Err(classify_keyring_error(&err)),
                }
            }
        }

        Ok(())
    }
}

/// Provider-scoped secret and metadata vault.
///
/// Stores secret payloads in the OS keyring under `(KR_SERVICE, "{provider_id}:{key}")`,
/// falling back to `0o600` JSON files under `<secrets_dir>/<provider_id>/<key>.json` (in a
/// `0o700` directory) only when the keyring errors. Non-secret metadata is stored directly in
/// `<secrets_dir>/<provider_id>/<key>.json` (`0o600`). Secrets are NEVER stored in SQLite.
pub struct ProviderSecretVault<S: SecretStore> {
    settings: AppSettings,
    store: S,
    provider_id: String,
}

impl ProviderSecretVault<OsKeyringStore> {
    pub fn os_default(settings: &AppSettings, provider_id: impl Into<String>) -> Self {
        Self::new(settings, OsKeyringStore, provider_id)
    }
}

impl<S: SecretStore> ProviderSecretVault<S> {
    pub fn new(settings: &AppSettings, store: S, provider_id: impl Into<String>) -> Self {
        Self {
            settings: settings.clone(),
            store,
            provider_id: provider_id.into(),
        }
    }

    pub fn provider_id(&self) -> &str {
        &self.provider_id
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    fn keyring_user(&self, key: &str) -> Result<String, AuthError> {
        validate_segment("provider_id", &self.provider_id).map_err(|e| {
            AuthError::PersistenceFailed {
                detail: e.to_string(),
            }
        })?;
        validate_segment("secret key", key).map_err(|e| AuthError::PersistenceFailed {
            detail: e.to_string(),
        })?;
        Ok(format!("{}:{key}", self.provider_id))
    }

    fn item_file_path(&self, key: &str) -> Result<PathBuf, AuthError> {
        validate_segment("secret key", key).map_err(|e| AuthError::PersistenceFailed {
            detail: e.to_string(),
        })?;
        let dir = self
            .settings
            .provider_secrets_dir(&self.provider_id)
            .map_err(|e| AuthError::PersistenceFailed {
                detail: e.to_string(),
            })?;
        Ok(dir.join(format!("{key}.json")))
    }

    fn ensure_item_file_path(&self, key: &str) -> Result<PathBuf, AuthError> {
        validate_segment("secret key", key).map_err(|e| AuthError::PersistenceFailed {
            detail: e.to_string(),
        })?;
        let dir = self
            .settings
            .ensure_provider_secrets_dir(&self.provider_id)
            .map_err(|e| AuthError::PersistenceFailed {
                detail: e.to_string(),
            })?;
        Ok(dir.join(format!("{key}.json")))
    }

    /// Persist a JSON secret to the keyring (`"nexa"`, `"{provider_id}:{key}"`), falling back
    /// to `<secrets_dir>/<provider_id>/<key>.json` (`0o600` on Unix) if the keyring fails.
    pub fn save_json_secret<T: Serialize>(&self, key: &str, value: &T) -> Result<(), AuthError> {
        let kr_user = self.keyring_user(key)?;
        let envelope = SecretEnvelope {
            _nexa_vault_v: SECRET_ENVELOPE_VERSION,
            saved_at_ms: next_saved_at_ms(),
            data: value,
        };
        let payload =
            serde_json::to_string(&envelope).map_err(|err| AuthError::PersistenceFailed {
                detail: err.to_string(),
            })?;

        match self.store.set_secret(KR_SERVICE, &kr_user, &payload) {
            Ok(()) => {
                if let Ok(file_path) = self.item_file_path(key)
                    && file_path.exists()
                {
                    let _ = fs::remove_file(&file_path);
                }
                Ok(())
            }
            Err(kr_err) => {
                tracing::warn!(
                    provider = %self.provider_id,
                    key = %key,
                    error = %kr_err,
                    "keyring write failed; falling back to 0o600 secret file"
                );
                let file_path =
                    self.ensure_item_file_path(key)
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
                // Best-effort clear any older keyring copy so it cannot shadow the newer file.
                let _ = self.store.delete_secret(KR_SERVICE, &kr_user);
                Ok(())
            }
        }
    }

    /// Load a JSON secret from keyring or fallback file, preserving whichever copy is newer and
    /// reconciling into the keyring when possible.
    pub fn load_json_secret<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let kr_user = self.keyring_user(key).ok()?;
        let kr_candidate = match self.store.get_secret(KR_SERVICE, &kr_user) {
            Ok(Some(raw)) => decode_secret::<T>(&raw, 0),
            Ok(None) => None,
            Err(err) => {
                tracing::warn!(
                    provider = %self.provider_id,
                    key = %key,
                    error = %err,
                    "keyring read failed; checking fallback secret file"
                );
                None
            }
        };

        let file_path = self.item_file_path(key).ok();
        let file_candidate = file_path.as_ref().and_then(|path| {
            let raw = fs::read_to_string(path).ok()?;
            let decoded = decode_secret::<T>(&raw, fallback_file_mtime_ms(path))?;
            Some((path.clone(), raw, decoded))
        });

        match (kr_candidate, file_candidate) {
            (Some(kr), Some((path, file_raw, file))) => {
                let prefer_file = file.saved_at_ms > kr.saved_at_ms
                    || (file.saved_at_ms == kr.saved_at_ms && kr.saved_at_ms == 0);
                if prefer_file {
                    let payload =
                        payload_for_migration(&file_raw, file.saved_at_ms, file.is_enveloped);
                    if self
                        .store
                        .set_secret(KR_SERVICE, &kr_user, &payload)
                        .is_ok()
                    {
                        let _ = fs::remove_file(&path);
                    }
                    Some(file.value)
                } else {
                    let _ = fs::remove_file(&path);
                    Some(kr.value)
                }
            }
            (Some(kr), None) => {
                if let Some(path) = file_path
                    && path.exists()
                {
                    let _ = fs::remove_file(&path);
                }
                Some(kr.value)
            }
            (None, Some((path, file_raw, file))) => {
                let payload = payload_for_migration(&file_raw, file.saved_at_ms, file.is_enveloped);
                if self
                    .store
                    .set_secret(KR_SERVICE, &kr_user, &payload)
                    .is_ok()
                {
                    let _ = fs::remove_file(&path);
                }
                Some(file.value)
            }
            (None, None) => None,
        }
    }

    /// Remove a secret from both keyring and fallback file.
    pub fn clear_secret(&self, key: &str) -> Result<(), AuthError> {
        let kr_user = self.keyring_user(key)?;
        let kr_res = self.store.delete_secret_detailed(KR_SERVICE, &kr_user);
        let (fallback_existed, file_res) = match self.item_file_path(key) {
            Ok(path) => {
                let existed = path.exists();
                let res = match fs::remove_file(&path) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.to_string()),
                };
                (existed, res)
            }
            Err(e) => (false, Err(e.to_string())),
        };

        match (kr_res, file_res) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(e1), Err(e2)) => Err(AuthError::PersistenceFailed {
                detail: format!("keyring: {}; file: {e2}", e1.message),
            }),
            (Ok(()), Err(e)) => Err(AuthError::PersistenceFailed { detail: e }),
            (Err(kr_err), Ok(())) => match self.store.get_secret_detailed(KR_SERVICE, &kr_user) {
                Ok(Some(_)) => Err(AuthError::PersistenceFailed {
                    detail: format!(
                        "keyring delete failed and secret remains readable: {}",
                        kr_err.message
                    ),
                }),
                Ok(None) => {
                    tracing::warn!(
                        provider = %self.provider_id,
                        key = %key,
                        error = %kr_err.message,
                        fallback_removed = fallback_existed,
                        "keyring delete failed, but no secret remains in keyring"
                    );
                    Ok(())
                }
                Err(read_err) if kr_err.unavailable && read_err.unavailable => {
                    tracing::warn!(
                        provider = %self.provider_id,
                        key = %key,
                        delete_error = %kr_err.message,
                        read_error = %read_err.message,
                        fallback_removed = fallback_existed,
                        "keyring unavailable during clear_secret; no fallback secret file remains"
                    );
                    Ok(())
                }
                Err(read_err) => Err(AuthError::PersistenceFailed {
                    detail: format!(
                        "keyring locked or inaccessible during clear_secret (delete: {}; read: {})",
                        kr_err.message, read_err.message
                    ),
                }),
            },
        }
    }

    /// Save non-secret provider metadata (e.g., cached profile) to
    /// `<secrets_dir>/<provider_id>/<key>.json` (`0o600` on Unix).
    pub fn save_metadata<T: Serialize>(&self, key: &str, value: &T) -> Result<(), AuthError> {
        let path = self.ensure_item_file_path(key)?;
        let bytes = serde_json::to_vec_pretty(value).map_err(|e| AuthError::PersistenceFailed {
            detail: e.to_string(),
        })?;
        write_atomic(&path, &bytes, true).map_err(|e| AuthError::PersistenceFailed {
            detail: e.to_string(),
        })
    }

    /// Load cached provider metadata from `<secrets_dir>/<provider_id>/<key>.json`, if valid.
    pub fn load_metadata<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let path = self.item_file_path(key).ok()?;
        let raw = fs::read_to_string(&path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Delete cached provider metadata `<secrets_dir>/<provider_id>/<key>.json` if present.
    pub fn clear_metadata(&self, key: &str) -> Result<(), AuthError> {
        let path = self.item_file_path(key)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AuthError::PersistenceFailed {
                detail: e.to_string(),
            }),
        }
    }
}

fn now_unix_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_keyring_error_separates_unavailable_from_locked() {
        assert!(classify_keyring_error(&keyring_core::Error::NoDefaultStore).unavailable);
        assert!(
            classify_keyring_error(&keyring_core::Error::NotSupportedByStore(
                "unsupported".to_string()
            ))
            .unavailable
        );

        let no_access = classify_keyring_error(&keyring_core::Error::NoStorageAccess(Box::new(
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "keychain locked"),
        )));
        assert!(!no_access.unavailable);

        let platform_failure = classify_keyring_error(&keyring_core::Error::PlatformFailure(
            Box::new(std::io::Error::other("errSecInteractionNotAllowed")),
        ));
        assert!(!platform_failure.unavailable);
    }

    #[test]
    fn is_os_keyring_disabled_recognizes_truthy_values() {
        assert!(!is_os_keyring_disabled(None));
        assert!(!is_os_keyring_disabled(Some("")));
        assert!(!is_os_keyring_disabled(Some("0")));
        assert!(!is_os_keyring_disabled(Some("false")));
        assert!(!is_os_keyring_disabled(Some("no")));
        assert!(is_os_keyring_disabled(Some("1")));
        assert!(is_os_keyring_disabled(Some("true")));
        assert!(is_os_keyring_disabled(Some(" TRUE ")));
        assert!(is_os_keyring_disabled(Some("yes")));
        assert!(is_os_keyring_disabled(Some("Yes")));
    }

    #[test]
    fn unavailable_secret_store_roundtrips_via_vault_fallback_files() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let vault = ProviderSecretVault::new(&settings, UnavailableSecretStore, "hssk");

        let token = TokenData::from_token("tok_secret_1234567890", Some(2_000_000_000));
        vault.save_json_secret("token", &token).unwrap();

        let secret_file = settings
            .provider_secrets_dir("hssk")
            .unwrap()
            .join("token.json");
        assert!(secret_file.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = fs::metadata(&secret_file).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600);
        }

        let loaded: TokenData = vault
            .load_json_secret("token")
            .expect("loaded fallback token");
        assert_eq!(loaded.token, token.token);
        assert_eq!(loaded.exp, token.exp);
        assert!((loaded.captured_at - token.captured_at).abs() < 1e-6);

        vault.clear_secret("token").unwrap();
        assert!(!secret_file.exists());
        assert_eq!(vault.load_json_secret::<TokenData>("token"), None);
    }
}
