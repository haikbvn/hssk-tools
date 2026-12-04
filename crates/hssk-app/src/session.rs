//! Authentication, session restore, logout, and facility readiness checks.

use std::sync::Arc;

use serde_json::Value;
use zeroize::Zeroizing;

use hssk_jobs::operation::BatchMode;
use hssk_platform::auth::{
    AuthClient, AuthSession, Credentials, OsKeyringStore, OtpCode, ProfileData, ProfileOutcome,
    SecretStore, SigninChallenge, SigninOutcome, TokenData, TokenStore, clear_profile,
    load_profile,
};
use hssk_platform::config::Settings;
use hssk_platform::errors::{AuthError, HsskError};
use hssk_schema::mapping::MappingConfig;

#[derive(Clone)]
struct SharedSecretStore(Arc<dyn SecretStore>);

impl SecretStore for SharedSecretStore {
    fn get_secret(&self, service: &str, user: &str) -> Result<Option<String>, String> {
        self.0.get_secret(service, user)
    }

    fn set_secret(&self, service: &str, user: &str, secret: &str) -> Result<(), String> {
        self.0.set_secret(service, user, secret)
    }

    fn delete_secret(&self, service: &str, user: &str) -> Result<(), String> {
        self.0.delete_secret(service, user)
    }
}

/// Snapshot of locally persisted session state (token + cached facility profile).
#[derive(Debug, Clone)]
pub struct RestoredSession {
    pub token: Option<TokenData>,
    pub profile: Option<ProfileData>,
}

impl RestoredSession {
    /// Return the stored token only if it is still valid with `skew_secs` margin.
    pub fn valid_token(&self, skew_secs: i64) -> Option<&TokenData> {
        self.token.as_ref().filter(|t| t.is_valid(skew_secs))
    }

    /// Returns `true` when a non-expired token is present.
    pub fn has_valid_token(&self, skew_secs: i64) -> bool {
        self.valid_token(skew_secs).is_some()
    }
}

/// Origin of a resolved `healthfacilitiesId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacilitySource {
    Profile,
    MappingDefault,
}

/// Live-push facility readiness state for a batch operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FacilityReadiness {
    Ready {
        facility_id: String,
        source: FacilitySource,
    },
    Missing,
    NotRequired,
}

impl FacilityReadiness {
    /// Returns `true` when the operation can proceed (either `Ready` or `NotRequired`).
    pub fn is_ready(&self) -> bool {
        !matches!(self, Self::Missing)
    }
}

/// Extract `defaults.medicalRecordInfo.healthfacilitiesId` as a trimmed non-empty string.
pub fn extract_mapping_default_facility_from_config(mapping: &MappingConfig) -> Option<String> {
    let val = mapping
        .defaults
        .medical_record_info
        .get("healthfacilitiesId")?;
    match val {
        Value::Null => None,
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        other => {
            let s = other.to_string();
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    }
}

/// Resolve the active `healthfacilitiesId` (account profile wins over mapping default if set,
/// matching payload builder precedence).
pub fn resolve_facility_id(
    profile: Option<&ProfileData>,
    mapping_default_facility: Option<&str>,
) -> Option<(String, FacilitySource)> {
    if let Some(fid) = profile
        .and_then(|p| p.healthfacilities_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some((fid.to_string(), FacilitySource::Profile));
    }
    if let Some(fid) = mapping_default_facility
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some((fid.to_string(), FacilitySource::MappingDefault));
    }
    None
}

/// Return `true` when a facility ID is available from either `profile` or `mapping_default_facility`.
pub fn has_resolved_facility_id(
    profile: Option<&ProfileData>,
    mapping_default_facility: Option<&str>,
) -> bool {
    resolve_facility_id(profile, mapping_default_facility).is_some()
}

/// Evaluate whether facility metadata satisfies live-push prerequisites for `mode`.
///
/// `Create` requires a facility ID upfront; `Update` falls back to server record detail
/// and `Delete` does not require a facility ID.
pub fn check_facility_readiness(
    mode: BatchMode,
    profile: Option<&ProfileData>,
    mapping: Option<&MappingConfig>,
) -> FacilityReadiness {
    if mode != BatchMode::Create {
        return FacilityReadiness::NotRequired;
    }
    let mapping_default = mapping.and_then(extract_mapping_default_facility_from_config);
    match resolve_facility_id(profile, mapping_default.as_deref()) {
        Some((facility_id, source)) => FacilityReadiness::Ready {
            facility_id,
            source,
        },
        None => FacilityReadiness::Missing,
    }
}

/// Coordinates 2-step HSSK login, token/profile persistence, logout, and facility readiness.
#[derive(Clone)]
pub struct SessionService {
    settings: Settings,
    secret_store: Arc<dyn SecretStore>,
}

impl SessionService {
    /// Create a [`SessionService`] backed by the OS keyring (with `0o600` file fallback).
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            secret_store: Arc::new(OsKeyringStore),
        }
    }

    /// Create a [`SessionService`] with an injected [`SecretStore`] (e.g. `InMemorySecretStore`).
    pub fn with_secret_store(settings: Settings, secret_store: Arc<dyn SecretStore>) -> Self {
        Self {
            settings,
            secret_store,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn token_store(&self) -> TokenStore<'_, SharedSecretStore> {
        TokenStore::with_store(&self.settings, SharedSecretStore(self.secret_store.clone()))
    }

    /// Step 1 of login: submit username + password via `signin_v2` to trigger OTP SMS.
    pub async fn initiate_signin(&self, creds: &Credentials) -> Result<SigninChallenge, AuthError> {
        let client = AuthClient::new(self.settings.clone())?;
        client.initiate_signin(creds).await
    }

    /// Step 1 of login: submit username + password via `signin_v2`, returning either an OTP
    /// challenge (`code == 200`) or an immediately issued token (`code == 202`).
    pub async fn initiate_signin_outcome(
        &self,
        creds: &Credentials,
    ) -> Result<SigninOutcome, AuthError> {
        let client = AuthClient::new(self.settings.clone())?;
        client.initiate_signin_outcome(creds).await
    }

    /// Request OTP re-delivery via `POST /api/v1/resource/authentication/send-otp`.
    pub async fn resend_otp(&self, creds: &Credentials) -> Result<(), AuthError> {
        let client = AuthClient::new(self.settings.clone())?;
        client.resend_otp(creds).await
    }

    /// Step 2a of login: verify OTP via `check-otp` without persisting yet.
    pub async fn verify_otp(
        &self,
        creds: &Credentials,
        otp: &OtpCode,
    ) -> Result<TokenData, AuthError> {
        let client = AuthClient::new(self.settings.clone())?;
        client.verify_otp(creds, otp).await
    }

    /// Step 2b of login: persist verified token, clear stale profile, and hydrate facility profile.
    pub async fn commit_authenticated_session(
        &self,
        token: TokenData,
    ) -> Result<AuthSession, AuthError> {
        let client = AuthClient::new(self.settings.clone())?;
        let store = self.token_store();
        client.commit_authenticated_session(&store, token).await
    }

    /// Verify OTP and commit the authenticated session (token persistence + profile hydration).
    pub async fn verify_otp_and_commit(
        &self,
        creds: &Credentials,
        otp: &OtpCode,
    ) -> Result<AuthSession, AuthError> {
        let client = AuthClient::new(self.settings.clone())?;
        let token = client.verify_otp(creds, otp).await?;
        let store = self.token_store();
        client.commit_authenticated_session(&store, token).await
    }

    /// Re-fetch and cache the facility profile for an already-authenticated token.
    pub async fn refresh_profile(&self, token: &str) -> Result<ProfileOutcome, AuthError> {
        let client = AuthClient::new(self.settings.clone())?;
        client.refresh_profile(&self.settings, token).await
    }

    /// Restore any saved token and cached facility profile from local storage.
    pub fn restore_session(&self) -> RestoredSession {
        let token = self.token_store().load_token();
        let profile = load_profile(&self.settings);
        RestoredSession { token, profile }
    }

    /// Load cached facility profile metadata, if present.
    pub fn load_cached_profile(&self) -> Option<ProfileData> {
        load_profile(&self.settings)
    }

    /// Load a non-expired [`TokenData`], returning [`HsskError::AuthExpired`] if missing/expired.
    pub fn load_valid_token_data(&self) -> Result<TokenData, HsskError> {
        let Some(token_data) = self.token_store().load_token() else {
            return Err(HsskError::AuthExpired(
                "No saved authentication token found. Please sign in first.".to_string(),
            ));
        };
        if !token_data.is_valid(self.settings.token_exp_skew) {
            return Err(HsskError::AuthExpired(
                "Saved authentication token is expired or expiring soon. Please sign in again."
                    .to_string(),
            ));
        }
        Ok(token_data)
    }

    /// Load a valid Bearer token string wrapped in [`Zeroizing`].
    pub fn load_valid_token(&self) -> Result<Zeroizing<String>, HsskError> {
        Ok(Zeroizing::new(self.load_valid_token_data()?.token))
    }

    /// Clear persisted token and cached facility profile.
    pub fn logout(&self) -> Result<(), AuthError> {
        self.token_store().clear_token()?;
        clear_profile(&self.settings).map_err(|err| AuthError::PersistenceFailed {
            detail: err.to_string(),
        })?;
        Ok(())
    }

    /// Check whether the current cached profile or `mapping` satisfies live-push facility rules.
    pub fn check_live_facility_readiness(
        &self,
        mode: BatchMode,
        mapping: Option<&MappingConfig>,
    ) -> FacilityReadiness {
        let profile = self.load_cached_profile();
        check_facility_readiness(mode, profile.as_ref(), mapping)
    }
}
