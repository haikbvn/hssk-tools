//! HSSK 2-step authentication (`signin_v2` -> `check-otp` -> `send-otp`) and facility profile metadata.

pub mod login;
pub mod profile;

use nexa_platform::config::AppSettings;
pub use nexa_platform::secrets::{
    Credentials, InMemorySecretStore, KR_SERVICE, OsKeyringStore, OtpCode, ProviderSecretVault,
    SecretStore, TokenData, decode_exp, mask,
};

pub use crate::config::HSSK_PROVIDER_ID;
pub use login::{
    AuthSession, HsskAuthClient, ProfileOutcome, SigninChallenge, SigninOutcome,
    build_auth_headers, mask_phone_defensively,
};
pub use profile::{
    ProfileData, clear_profile, extract_facility_id, fetch_profile, load_profile, parse_profile,
    save_profile,
};

pub const HSSK_TOKEN_SECRET_KEY: &str = "token";
pub const HSSK_PROFILE_METADATA_KEY: &str = "profile";

/// Construct the provider-scoped secret/metadata vault for `hssk`.
pub fn hssk_vault<S: SecretStore>(settings: &AppSettings, secrets: S) -> ProviderSecretVault<S> {
    ProviderSecretVault::new(settings, secrets, HSSK_PROVIDER_ID)
}
