//! HSSK authentication, session restore, logout, and facility readiness checks.

use std::sync::Arc;

use serde_json::Value;
use zeroize::Zeroizing;

use nexa_batch::operation::BatchMode;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::{AuthError, NexaError};
use nexa_platform::secrets::{
    Credentials, OsKeyringStore, OtpCode, ProviderSecretVault, SecretStore, TokenData,
};
use nexa_tabular::mapping::MappingConfig;

use crate::auth::{
    AuthSession, HSSK_PROFILE_METADATA_KEY, HSSK_TOKEN_SECRET_KEY, HsskAuthClient, ProfileData,
    ProfileOutcome, SigninChallenge, SigninOutcome, hssk_vault,
};
use crate::config::HsskConfig;

/// Snapshot of locally persisted HSSK session state (token + cached facility profile).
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
pub struct HsskSessionService {
    settings: AppSettings,
    config: HsskConfig,
    secret_store: Arc<dyn SecretStore>,
}

impl HsskSessionService {
    /// Create an [`HsskSessionService`] backed by the OS keyring (with `0o600` file fallback).
    pub fn new(settings: AppSettings, config: HsskConfig) -> Self {
        Self {
            settings,
            config,
            secret_store: Arc::new(OsKeyringStore),
        }
    }

    /// Create an [`HsskSessionService`] with an injected [`SecretStore`] (e.g. `InMemorySecretStore`).
    pub fn with_secret_store(
        settings: AppSettings,
        config: HsskConfig,
        secret_store: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            settings,
            config,
            secret_store,
        }
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn config(&self) -> &HsskConfig {
        &self.config
    }

    fn vault(&self) -> ProviderSecretVault<Arc<dyn SecretStore>> {
        hssk_vault(&self.settings, self.secret_store.clone())
    }

    /// Step 1 of login: submit username + password via `signin_v2` to trigger OTP SMS.
    pub async fn initiate_signin(&self, creds: &Credentials) -> Result<SigninChallenge, AuthError> {
        let client = HsskAuthClient::new(self.config.clone())?;
        client.initiate_signin(creds).await
    }

    /// Step 1 of login: submit username + password via `signin_v2`, returning either an OTP
    /// challenge (`code == 200`) or an immediately issued token (`code == 202`).
    pub async fn initiate_signin_outcome(
        &self,
        creds: &Credentials,
    ) -> Result<SigninOutcome, AuthError> {
        let client = HsskAuthClient::new(self.config.clone())?;
        client.initiate_signin_outcome(creds).await
    }

    /// Request OTP re-delivery via `POST /api/v1/resource/authentication/send-otp`.
    pub async fn resend_otp(&self, creds: &Credentials) -> Result<(), AuthError> {
        let client = HsskAuthClient::new(self.config.clone())?;
        client.resend_otp(creds).await
    }

    /// Step 2a of login: verify OTP via `check-otp` without persisting yet.
    pub async fn verify_otp(
        &self,
        creds: &Credentials,
        otp: &OtpCode,
    ) -> Result<TokenData, AuthError> {
        let client = HsskAuthClient::new(self.config.clone())?;
        client.verify_otp(creds, otp).await
    }

    /// Step 2b of login: persist verified token, clear stale profile, and hydrate facility profile.
    pub async fn commit_authenticated_session(
        &self,
        token: TokenData,
    ) -> Result<AuthSession, AuthError> {
        let client = HsskAuthClient::new(self.config.clone())?;
        let vault = self.vault();
        client.commit_authenticated_session(&vault, token).await
    }

    /// Verify OTP and commit the authenticated session (token persistence + profile hydration).
    pub async fn verify_otp_and_commit(
        &self,
        creds: &Credentials,
        otp: &OtpCode,
    ) -> Result<AuthSession, AuthError> {
        let client = HsskAuthClient::new(self.config.clone())?;
        let token = client.verify_otp(creds, otp).await?;
        let vault = self.vault();
        client.commit_authenticated_session(&vault, token).await
    }

    /// Re-fetch and cache the facility profile for an already-authenticated token.
    pub async fn refresh_profile(&self, token: &str) -> Result<ProfileOutcome, AuthError> {
        let client = HsskAuthClient::new(self.config.clone())?;
        let vault = self.vault();
        client.refresh_profile(&vault, token).await
    }

    /// Restore any saved token and cached facility profile from local storage.
    pub fn restore_session(&self) -> RestoredSession {
        let vault = self.vault();
        let token = vault.load_json_secret::<TokenData>(HSSK_TOKEN_SECRET_KEY);
        let profile = vault.load_metadata::<ProfileData>(HSSK_PROFILE_METADATA_KEY);
        RestoredSession { token, profile }
    }

    /// Load cached facility profile metadata, if present.
    pub fn load_cached_profile(&self) -> Option<ProfileData> {
        self.vault()
            .load_metadata::<ProfileData>(HSSK_PROFILE_METADATA_KEY)
    }

    /// Load a non-expired [`TokenData`], returning [`NexaError::AuthExpired`] if missing/expired.
    pub fn load_valid_token_data(&self) -> Result<TokenData, NexaError> {
        let Some(token_data) = self
            .vault()
            .load_json_secret::<TokenData>(HSSK_TOKEN_SECRET_KEY)
        else {
            return Err(NexaError::AuthExpired(
                "No saved authentication token found. Please sign in first.".to_string(),
            ));
        };
        if !token_data.is_valid(self.config.token_exp_skew) {
            return Err(NexaError::AuthExpired(
                "Saved authentication token is expired or expiring soon. Please sign in again."
                    .to_string(),
            ));
        }
        Ok(token_data)
    }

    /// Load a valid Bearer token string wrapped in [`Zeroizing`].
    pub fn load_valid_token(&self) -> Result<Zeroizing<String>, NexaError> {
        Ok(Zeroizing::new(self.load_valid_token_data()?.token))
    }

    /// Clear persisted token and cached facility profile.
    pub fn logout(&self) -> Result<(), AuthError> {
        let vault = self.vault();
        let secret_res = vault.clear_secret(HSSK_TOKEN_SECRET_KEY);
        let meta_res = vault.clear_metadata(HSSK_PROFILE_METADATA_KEY);
        match (secret_res, meta_res) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(e1), Err(e2)) => Err(AuthError::PersistenceFailed {
                detail: format!("secret: {e1}; metadata: {e2}"),
            }),
            (Err(e), Ok(())) | (Ok(()), Err(e)) => Err(e),
        }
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
