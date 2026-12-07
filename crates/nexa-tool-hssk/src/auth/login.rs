use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use nexa_platform::errors::AuthError;
use nexa_platform::http::{
    HeaderProfile, build_http_client_for_url, insert_browser_fingerprint_headers,
    insert_origin_and_referer, parse_retry_after_secs,
};
use nexa_platform::secrets::{
    Credentials, OtpCode, ProviderSecretVault, SecretStore, TokenData, decode_exp,
};

use crate::auth::profile::{ProfileData, fetch_profile};
use crate::auth::{HSSK_PROFILE_METADATA_KEY, HSSK_TOKEN_SECRET_KEY};
use crate::config::HsskConfig;

static SESSION_METADATA_LOCK: Mutex<()> = Mutex::new(());

/// Clear HSSK token secret and cached `profile.json` under `SESSION_METADATA_LOCK`
/// so an in-flight `refresh_profile` cannot recreate `profile.json` after sign-out.
pub fn clear_hssk_session<S: SecretStore>(vault: &ProviderSecretVault<S>) -> Result<(), AuthError> {
    let _guard = SESSION_METADATA_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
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

fn save_profile_if_token_matches<S: SecretStore>(
    vault: &ProviderSecretVault<S>,
    expected_token: &str,
    profile_data: &ProfileData,
) -> Result<bool, AuthError> {
    let _guard = SESSION_METADATA_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let current_token = vault.load_json_secret::<TokenData>(HSSK_TOKEN_SECRET_KEY);
    if current_token.as_ref().map(|t| t.token.as_str()) != Some(expected_token) {
        return Ok(false);
    }
    vault.save_metadata(HSSK_PROFILE_METADATA_KEY, profile_data)?;
    Ok(true)
}

/// Challenge returned by `POST /api/v1/resource/authentication/signin_v2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigninChallenge {
    pub masked_phone: String,
    pub message: String,
}

/// Outcome returned by `POST /api/v1/resource/authentication/signin_v2`.
#[derive(Debug, Clone, PartialEq)]
pub enum SigninOutcome {
    OtpRequired(SigninChallenge),
    Authenticated(TokenData),
}

/// Profile hydration outcome after OTP sign-in completes.
#[derive(Debug, Clone, PartialEq)]
pub enum ProfileOutcome {
    Loaded(ProfileData),
    Unavailable { reason: String },
}

/// Completed session containing persisted token metadata and optional profile.
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub token: TokenData,
    pub profile: ProfileOutcome,
}

#[derive(Serialize)]
struct SigninV2Request<'a> {
    username: &'a str,
    password: &'a str,
}

#[derive(Serialize)]
struct OtpPayloadRequest<'a> {
    username: &'a str,
    password: &'a str,
    #[serde(rename = "phoneNumber")]
    phone_number: Option<&'a str>,
    otp: Option<&'a str>,
    captcha: Option<&'a str>,
}

#[derive(Deserialize)]
struct ApiEnvelope<T> {
    #[serde(default)]
    code: i64,
    data: Option<T>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize)]
struct CheckOtpTokenPayload {
    access_token: String,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    token_type: Option<String>,
}

/// Build headers for HSSK auth/profile endpoints.
///
/// Wire parity: sends `Origin` and `Referer` in **both** [`HeaderProfile::Native`] and
/// [`HeaderProfile::Browser`], and `User-Agent: nexa/<version>` in [`HeaderProfile::Native`].
pub fn build_auth_headers(config: &HsskConfig) -> Result<HeaderMap, AuthError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/plain, */*"),
    );
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    insert_origin_and_referer(&mut headers, &config.login_url);

    match config.auth_header_profile {
        HeaderProfile::Native => {
            let ua = HeaderProfile::native_user_agent();
            let ua_val = HeaderValue::from_str(&ua).map_err(|err| AuthError::Network {
                detail: err.to_string(),
            })?;
            headers.insert(USER_AGENT, ua_val);
        }
        HeaderProfile::Browser => {
            insert_browser_fingerprint_headers(&mut headers);
        }
    }

    Ok(headers)
}

/// HTTP client implementing HSSK 2-step authentication (`signin_v2` -> `check-otp`).
/// Enforces HTTPS for non-loopback endpoints, zero automatic retries, and no redirects.
pub struct HsskAuthClient {
    config: HsskConfig,
    http: Client,
    base_url: String,
}

impl HsskAuthClient {
    pub fn new(config: HsskConfig) -> Result<Self, AuthError> {
        let base_url = validate_portal_base_url(&config.base_url)?;
        let http = build_http_client_for_url(
            Some(&base_url),
            None,
            config.http.connect_timeout,
            config.http.read_timeout,
        )
        .map_err(|err| AuthError::Network {
            detail: err.to_string(),
        })?;

        Ok(Self {
            config,
            http,
            base_url,
        })
    }

    pub fn config(&self) -> &HsskConfig {
        &self.config
    }

    /// Build clean native or WAF-fallback browser headers for HSSK auth/profile endpoints.
    ///
    /// Wire parity: sends `Origin` and `Referer` in both `Native` and `Browser` profiles.
    pub fn build_headers(&self) -> Result<HeaderMap, AuthError> {
        build_auth_headers(&self.config)
    }

    async fn post_auth_envelope<B: Serialize>(
        &self,
        endpoint_path: &str,
        endpoint_label: &str,
        body: &B,
        rate_limit_fallback: &str,
    ) -> Result<(ApiEnvelope<Value>, Option<u64>), AuthError> {
        let url = format!("{}{endpoint_path}", self.base_url);
        let headers = self.build_headers()?;

        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .json(body)
            .send()
            .await
            .map_err(map_reqwest_error)?;

        let status = resp.status();
        if status.is_redirection() {
            return Err(AuthError::UnexpectedRedirect {
                status: status.as_u16(),
            });
        }
        let retry_after = parse_retry_after_secs(resp.headers());
        let text = resp.text().await.map_err(map_reqwest_error)?;

        if status.as_u16() == 429 {
            return Err(AuthError::RateLimited {
                retry_after_secs: retry_after,
                message: extract_api_message(&text)
                    .unwrap_or_else(|| rate_limit_fallback.to_string()),
            });
        }
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(AuthError::InvalidCredentials {
                message: extract_api_message(&text)
                    .unwrap_or_else(|| format!("HTTP {}", status.as_u16())),
            });
        }
        if !status.is_success() {
            let msg = extract_api_message(&text)
                .unwrap_or_else(|| format!("HTTP {} from {endpoint_label}", status.as_u16()));
            return Err(AuthError::ChallengeFailed { message: msg });
        }

        let env: ApiEnvelope<Value> =
            serde_json::from_str(&text).map_err(|err| AuthError::MalformedResponse {
                detail: err.to_string(),
            })?;
        Ok((env, retry_after))
    }

    /// Step 1: submit username + password to `signin_v2`, returning either an OTP challenge
    /// (`code == 200`) or an immediately issued token (`code == 202`).
    pub async fn initiate_signin_outcome(
        &self,
        creds: &Credentials,
    ) -> Result<SigninOutcome, AuthError> {
        let username = validate_credentials(creds)?;
        let encoded_password = encode_password(creds.password.as_str());
        let body = SigninV2Request {
            username,
            password: encoded_password.as_str(),
        };

        let (env, retry_after) = self
            .post_auth_envelope(
                "/api/v1/resource/authentication/signin_v2",
                "signin_v2",
                &body,
                "Too many sign-in attempts",
            )
            .await?;
        let api_msg = env.message.clone().unwrap_or_default();

        if env.code == 202 {
            let data = env.data.ok_or_else(|| AuthError::MalformedResponse {
                detail: "signin_v2 code 202 response missing data payload".to_string(),
            })?;
            let payload: CheckOtpTokenPayload =
                serde_json::from_value(data).map_err(|err| AuthError::MalformedResponse {
                    detail: err.to_string(),
                })?;
            let token = parse_token_payload(payload)?;
            return Ok(SigninOutcome::Authenticated(token));
        }

        if env.code != 200 {
            if env.code == 429 {
                return Err(AuthError::RateLimited {
                    retry_after_secs: retry_after,
                    message: non_empty_or(api_msg, "Rate limited"),
                });
            }
            if matches!(env.code, 400 | 401 | 403) || looks_like_bad_credentials(&api_msg) {
                return Err(AuthError::InvalidCredentials {
                    message: non_empty_or(api_msg, "Invalid username or password"),
                });
            }
            return Err(AuthError::ChallengeFailed {
                message: non_empty_or(api_msg, format!("signin_v2 returned code {}", env.code)),
            });
        }

        let raw_phone = env
            .data
            .as_ref()
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AuthError::MalformedResponse {
                detail: "signin_v2 response missing masked phone string in data".to_string(),
            })?;
        let masked_phone = mask_phone_defensively(raw_phone);

        Ok(SigninOutcome::OtpRequired(SigninChallenge {
            masked_phone,
            message: api_msg,
        }))
    }

    /// Step 1: submit username + password to trigger OTP delivery via `signin_v2`.
    pub async fn initiate_signin(&self, creds: &Credentials) -> Result<SigninChallenge, AuthError> {
        match self.initiate_signin_outcome(creds).await? {
            SigninOutcome::OtpRequired(challenge) => Ok(challenge),
            SigninOutcome::Authenticated(_) => Err(AuthError::MalformedResponse {
                detail: "signin_v2 returned direct token without OTP challenge".to_string(),
            }),
        }
    }

    /// Request OTP re-delivery via `POST /api/v1/resource/authentication/send-otp`.
    pub async fn resend_otp(&self, creds: &Credentials) -> Result<(), AuthError> {
        let username = validate_credentials(creds)?;
        let encoded_password = encode_password(creds.password.as_str());
        let body = OtpPayloadRequest {
            username,
            password: encoded_password.as_str(),
            phone_number: None,
            otp: None,
            captcha: None,
        };

        let (env, retry_after) = self
            .post_auth_envelope(
                "/api/v1/resource/authentication/send-otp",
                "send-otp",
                &body,
                "Too many OTP resend attempts",
            )
            .await?;
        let api_msg = env.message.unwrap_or_default();

        if env.code == 200 {
            return Ok(());
        }
        if env.code == 429 || looks_like_otp_cooldown(&api_msg) {
            return Err(AuthError::RateLimited {
                retry_after_secs: retry_after,
                message: non_empty_or(api_msg, "Rate limited"),
            });
        }
        Err(AuthError::ChallengeFailed {
            message: non_empty_or(api_msg, format!("send-otp returned code {}", env.code)),
        })
    }

    /// Step 2: verify OTP via `check-otp`, validating Bearer token shape and TTL.
    pub async fn verify_otp(
        &self,
        creds: &Credentials,
        otp: &OtpCode,
    ) -> Result<TokenData, AuthError> {
        let username = validate_credentials(creds)?;
        let otp_trimmed = otp.as_str().trim();
        if otp_trimmed.is_empty() {
            return Err(AuthError::OtpRejected {
                message: "OTP must not be empty".to_string(),
            });
        }

        let url = format!("{}/api/v1/resource/authentication/check-otp", self.base_url);
        let headers = self.build_headers()?;
        let encoded_password = encode_password(creds.password.as_str());
        let body = OtpPayloadRequest {
            username,
            password: encoded_password.as_str(),
            phone_number: None,
            otp: Some(otp_trimmed),
            captcha: None,
        };

        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .json(&body)
            .send()
            .await
            .map_err(map_reqwest_error)?;

        let status = resp.status();
        if status.is_redirection() {
            return Err(AuthError::UnexpectedRedirect {
                status: status.as_u16(),
            });
        }
        let retry_after = parse_retry_after_secs(resp.headers());
        let text = resp.text().await.map_err(map_reqwest_error)?;

        if status.as_u16() == 429 {
            return Err(AuthError::RateLimited {
                retry_after_secs: retry_after,
                message: extract_api_message(&text)
                    .unwrap_or_else(|| "Too many OTP attempts".to_string()),
            });
        }
        if !status.is_success() {
            let api_msg = extract_api_message(&text)
                .unwrap_or_else(|| format!("HTTP {} from check-otp", status.as_u16()));
            if matches!(status.as_u16(), 400 | 401 | 403) {
                return Err(classify_otp_failure(&api_msg));
            }
            return Err(AuthError::ChallengeFailed { message: api_msg });
        }

        let env: ApiEnvelope<CheckOtpTokenPayload> =
            serde_json::from_str(&text).map_err(|err| AuthError::MalformedResponse {
                detail: err.to_string(),
            })?;
        let api_msg = env.message.clone().unwrap_or_default();

        if env.code != 200 {
            if env.code == 429 {
                return Err(AuthError::RateLimited {
                    retry_after_secs: retry_after,
                    message: non_empty_or(api_msg, "Rate limited"),
                });
            }
            return Err(classify_otp_failure(&non_empty_or(
                api_msg,
                format!("check-otp returned code {}", env.code),
            )));
        }

        let payload = env.data.ok_or_else(|| AuthError::MalformedResponse {
            detail: "check-otp response missing data payload".to_string(),
        })?;

        parse_token_payload(payload)
    }

    /// Persist a verified token first, clear any prior account's `profile.json`,
    /// and fetch+save the current facility profile (soft-failing profile errors).
    pub async fn commit_authenticated_session<S: SecretStore>(
        &self,
        vault: &ProviderSecretVault<S>,
        token: TokenData,
    ) -> Result<AuthSession, AuthError> {
        {
            let _guard = SESSION_METADATA_LOCK
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            vault.save_json_secret(HSSK_TOKEN_SECRET_KEY, &token)?;

            // Always clear stale facility metadata from an earlier account before querying the new one.
            if let Err(err) = vault.clear_metadata(HSSK_PROFILE_METADATA_KEY) {
                tracing::warn!(error = %err, "failed to clear prior profile.json before reload");
            }
        }

        let headers = self.build_headers()?;
        let profile =
            match fetch_profile(&self.config, &token.token, headers, Some(&self.http)).await {
                Ok(Some(profile_data)) => {
                    match save_profile_if_token_matches(vault, &token.token, &profile_data) {
                        Ok(true) => ProfileOutcome::Loaded(profile_data),
                        Ok(false) => ProfileOutcome::Unavailable {
                            reason: "session changed during profile refresh".to_string(),
                        },
                        Err(err) => {
                            tracing::warn!(error = %err, "failed to save profile.json");
                            ProfileOutcome::Loaded(profile_data)
                        }
                    }
                }
                Ok(None) => ProfileOutcome::Unavailable {
                    reason: "empty profile response".to_string(),
                },
                Err(err) => {
                    tracing::warn!(error = %err, "failed to fetch profile after login");
                    ProfileOutcome::Unavailable {
                        reason: err.to_string(),
                    }
                }
            };

        Ok(AuthSession { token, profile })
    }

    /// Retry fetching & caching the facility profile for an already-authenticated token.
    pub async fn refresh_profile<S: SecretStore>(
        &self,
        vault: &ProviderSecretVault<S>,
        token: &str,
    ) -> Result<ProfileOutcome, AuthError> {
        let headers = self.build_headers()?;
        match fetch_profile(&self.config, token, headers, Some(&self.http)).await? {
            Some(profile_data) => {
                if save_profile_if_token_matches(vault, token, &profile_data)? {
                    Ok(ProfileOutcome::Loaded(profile_data))
                } else {
                    Ok(ProfileOutcome::Unavailable {
                        reason: "session changed during profile refresh".to_string(),
                    })
                }
            }
            None => Ok(ProfileOutcome::Unavailable {
                reason: "empty profile response".to_string(),
            }),
        }
    }
}

fn validate_credentials(creds: &Credentials) -> Result<&str, AuthError> {
    let username = creds.username.trim();
    if username.is_empty() || creds.password.is_empty() {
        return Err(AuthError::InvalidCredentials {
            message: "username and password must not be empty".to_string(),
        });
    }
    Ok(username)
}

fn parse_token_payload(payload: CheckOtpTokenPayload) -> Result<TokenData, AuthError> {
    let token_type = payload.token_type.unwrap_or_default();
    if !token_type.trim().eq_ignore_ascii_case("Bearer") {
        return Err(AuthError::UnsupportedTokenType { got: token_type });
    }

    let access_token = payload.access_token.trim().to_string();
    if !is_valid_jwt_shape(&access_token) {
        return Err(AuthError::MalformedResponse {
            detail: "access_token is not a valid 3-segment JWT".to_string(),
        });
    }

    let captured_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let now_secs = captured_at.floor() as i64;
    let jwt_exp = decode_exp(&access_token);
    let ttl_exp = payload
        .expires_in
        .filter(|&secs| secs > 0)
        .map(|secs| now_secs.saturating_add(secs));
    let effective_exp = match (jwt_exp, ttl_exp) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };

    Ok(TokenData {
        token: access_token,
        captured_at,
        exp: effective_exp,
    })
}

fn encode_password(raw: &str) -> Zeroizing<String> {
    Zeroizing::new(STANDARD.encode(raw.as_bytes()))
}

/// Validate that an HSSK portal base URL uses `https://` (or loopback `http://` for local tests).
pub(crate) fn validate_portal_base_url(raw: &str) -> Result<String, AuthError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let url = Url::parse(trimmed).map_err(|_| AuthError::InsecureEndpoint {
        url: raw.to_string(),
    })?;
    let is_https = url.scheme().eq_ignore_ascii_case("https");
    let is_loopback_http = url.scheme().eq_ignore_ascii_case("http")
        && matches!(
            url.host_str(),
            Some("127.0.0.1") | Some("localhost") | Some("::1") | Some("[::1]")
        );
    if !is_https && !is_loopback_http {
        return Err(AuthError::InsecureEndpoint {
            url: raw.to_string(),
        });
    }
    Ok(trimmed.to_string())
}

fn is_valid_jwt_shape(token: &str) -> bool {
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return false;
    }
    let mut parts = token.split('.');
    let Some(h) = parts.next() else {
        return false;
    };
    let Some(p) = parts.next() else {
        return false;
    };
    let Some(s) = parts.next() else {
        return false;
    };
    parts.next().is_none() && !h.is_empty() && !p.is_empty() && !s.is_empty()
}

fn map_reqwest_error(err: reqwest::Error) -> AuthError {
    if err.is_timeout() {
        AuthError::Timeout
    } else {
        AuthError::Network {
            detail: err.to_string(),
        }
    }
}

fn extract_api_message(raw: &str) -> Option<String> {
    serde_json::from_str::<Value>(raw).ok().and_then(|v| {
        v.get("message")
            .or_else(|| v.get("error_description"))
            .or_else(|| v.get("error"))
            .and_then(|m| m.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    })
}

fn non_empty_or(value: String, fallback: impl Into<String>) -> String {
    if value.trim().is_empty() {
        fallback.into()
    } else {
        value
    }
}

/// Defensively mask phone numbers returned by `signin_v2` if the server didn't already mask them.
pub fn mask_phone_defensively(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "***".to_string();
    }
    if trimmed.contains('x') || trimmed.contains('X') || trimmed.contains('*') {
        return trimmed.to_string();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() < 6 {
        return "***".to_string();
    }
    let prefix: String = chars[..3].iter().collect();
    let masked_mid: String = std::iter::repeat_n('x', chars.len() - 5).collect();
    let suffix: String = chars[chars.len() - 2..].iter().collect();
    format!("{prefix}{masked_mid}{suffix}")
}

fn looks_like_bad_credentials(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("mật khẩu")
        || lower.contains("tài khoản")
        || lower.contains("invalid")
        || lower.contains("password")
        || lower.contains("username")
        || lower.contains("incorrect")
        || lower.contains("không đúng")
}

fn looks_like_otp_cooldown(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("90s")
        || lower.contains("90 giây")
        || lower.contains("cooldown")
        || lower.contains("rate limit")
        || lower.contains("too many")
        || lower.contains("quá nhiều")
        || lower.contains("thử lại sau")
        || lower.contains("vui lòng đợi")
        || lower.contains("vui lòng chờ")
        || lower.contains("wait")
}

fn classify_otp_failure(msg: &str) -> AuthError {
    let lower = msg.to_lowercase();
    if lower.contains("hết hạn") || lower.contains("expired") || lower.contains("timeout") {
        AuthError::OtpExpired {
            message: msg.to_string(),
        }
    } else {
        AuthError::OtpRejected {
            message: msg.to_string(),
        }
    }
}
