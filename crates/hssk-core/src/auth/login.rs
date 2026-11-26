use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::header::{
    ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, USER_AGENT,
};
use reqwest::{Client, Url, redirect};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use crate::auth::profile::{ProfileData, clear_profile, fetch_profile, save_profile};
use crate::auth::token_store::{SecretStore, TokenData, TokenStore, decode_exp};
use crate::config::{AuthHeaderProfile, Settings};
use crate::errors::AuthError;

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

/// Challenge returned by `POST /api/v1/resource/authentication/signin_v2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigninChallenge {
    pub masked_phone: String,
    pub message: String,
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
struct CheckOtpRequest<'a> {
    username: &'a str,
    password: &'a str,
    #[serde(rename = "phoneNumber")]
    phone_number: Option<&'a str>,
    otp: &'a str,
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

/// HTTP client implementing HSSK 2-step authentication (`signin_v2` -> `check-otp`).
/// Enforces HTTPS for non-loopback endpoints, zero automatic retries, and no redirects.
pub struct AuthClient {
    settings: Settings,
    http: Client,
    base_url: String,
}

impl AuthClient {
    pub fn new(settings: Settings) -> Result<Self, AuthError> {
        let base_url = validate_auth_base_url(&settings.base_url)?;
        let connect_timeout = Duration::from_secs_f64(settings.connect_timeout.max(0.1));
        let read_timeout = Duration::from_secs_f64(settings.read_timeout.max(0.1));

        let http = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(connect_timeout)
            .timeout(read_timeout)
            .build()
            .map_err(|err| AuthError::Network {
                detail: err.to_string(),
            })?;

        Ok(Self {
            settings,
            http,
            base_url,
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Build clean native or WAF-fallback browser headers for HSSK auth/profile endpoints.
    pub fn build_headers(&self) -> Result<HeaderMap, AuthError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

        let login_origin = self.settings.login_url.trim_end_matches('/');
        if let Ok(origin_val) = HeaderValue::from_str(login_origin) {
            headers.insert(ORIGIN, origin_val);
        }
        let referer = format!("{login_origin}/");
        if let Ok(ref_val) = HeaderValue::from_str(&referer) {
            headers.insert(REFERER, ref_val);
        }

        match self.settings.auth_header_profile {
            AuthHeaderProfile::Native => {
                let ua = format!("hssk-tools/{}", crate::crate_version());
                let ua_val = HeaderValue::from_str(&ua).map_err(|err| AuthError::Network {
                    detail: err.to_string(),
                })?;
                headers.insert(USER_AGENT, ua_val);
            }
            AuthHeaderProfile::Browser => {
                #[cfg(target_os = "windows")]
                {
                    headers.insert(
                        USER_AGENT,
                        HeaderValue::from_static(
                            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36",
                        ),
                    );
                    headers.insert(
                        HeaderName::from_static("sec-ch-ua-platform"),
                        HeaderValue::from_static("\"Windows\""),
                    );
                }
                #[cfg(not(target_os = "windows"))]
                {
                    headers.insert(
                        USER_AGENT,
                        HeaderValue::from_static(
                            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36",
                        ),
                    );
                    headers.insert(
                        HeaderName::from_static("sec-ch-ua-platform"),
                        HeaderValue::from_static("\"macOS\""),
                    );
                }
                headers.insert(
                    HeaderName::from_static("sec-ch-ua"),
                    HeaderValue::from_static(
                        "\"Chromium\";v=\"158\", \"Not.A/Brand\";v=\"24\", \"Google Chrome\";v=\"158\"",
                    ),
                );
                headers.insert(
                    HeaderName::from_static("sec-ch-ua-mobile"),
                    HeaderValue::from_static("?0"),
                );
            }
        }

        Ok(headers)
    }

    /// Step 1: submit username + password to trigger OTP delivery via `signin_v2`.
    pub async fn initiate_signin(&self, creds: &Credentials) -> Result<SigninChallenge, AuthError> {
        let username = creds.username.trim();
        if username.is_empty() || creds.password.is_empty() {
            return Err(AuthError::InvalidCredentials {
                message: "username and password must not be empty".to_string(),
            });
        }

        let url = format!("{}/api/v1/resource/authentication/signin_v2", self.base_url);
        let headers = self.build_headers()?;
        let encoded_password = encode_password(creds.password.as_str());
        let body = SigninV2Request {
            username,
            password: encoded_password.as_str(),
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
        let retry_after = parse_retry_after(resp.headers());
        let text = resp.text().await.map_err(map_reqwest_error)?;

        if status.as_u16() == 429 {
            return Err(AuthError::RateLimited {
                retry_after_secs: retry_after,
                message: extract_api_message(&text)
                    .unwrap_or_else(|| "Too many sign-in attempts".to_string()),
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
                .unwrap_or_else(|| format!("HTTP {} from signin_v2", status.as_u16()));
            return Err(AuthError::ChallengeFailed { message: msg });
        }

        let env: ApiEnvelope<Value> =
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

        Ok(SigninChallenge {
            masked_phone,
            message: api_msg,
        })
    }

    /// Step 2: verify OTP via `check-otp`, validating Bearer token shape and TTL.
    pub async fn verify_otp(
        &self,
        creds: &Credentials,
        otp: &OtpCode,
    ) -> Result<TokenData, AuthError> {
        let username = creds.username.trim();
        let otp_trimmed = otp.as_str().trim();
        if username.is_empty() || creds.password.is_empty() {
            return Err(AuthError::InvalidCredentials {
                message: "username and password must not be empty".to_string(),
            });
        }
        if otp_trimmed.is_empty() {
            return Err(AuthError::OtpRejected {
                message: "OTP must not be empty".to_string(),
            });
        }

        let url = format!("{}/api/v1/resource/authentication/check-otp", self.base_url);
        let headers = self.build_headers()?;
        let encoded_password = encode_password(creds.password.as_str());
        let body = CheckOtpRequest {
            username,
            password: encoded_password.as_str(),
            phone_number: None,
            otp: otp_trimmed,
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
        let retry_after = parse_retry_after(resp.headers());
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

    /// Persist a verified token first, clear any prior account's `profile.json`,
    /// and fetch+save the current facility profile (soft-failing profile errors).
    pub async fn commit_authenticated_session<S: SecretStore>(
        &self,
        store: &TokenStore<'_, S>,
        token: TokenData,
    ) -> Result<AuthSession, AuthError> {
        store.save_token(&token)?;

        // Always clear stale facility metadata from an earlier account before querying the new one.
        if let Err(err) = clear_profile(store.settings()) {
            tracing::warn!(error = %err, "failed to clear prior profile.json before reload");
        }

        let headers = self.build_headers()?;
        let profile =
            match fetch_profile(store.settings(), &token.token, headers, Some(&self.http)).await {
                Ok(Some(profile_data)) => {
                    if let Err(err) = save_profile(store.settings(), &profile_data) {
                        tracing::warn!(error = %err, "failed to save profile.json");
                    }
                    ProfileOutcome::Loaded(profile_data)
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
    pub async fn refresh_profile(
        &self,
        settings: &Settings,
        token: &str,
    ) -> Result<ProfileOutcome, AuthError> {
        let headers = self.build_headers()?;
        match fetch_profile(settings, token, headers, Some(&self.http)).await? {
            Some(profile_data) => {
                save_profile(settings, &profile_data).map_err(|err| {
                    AuthError::PersistenceFailed {
                        detail: err.to_string(),
                    }
                })?;
                Ok(ProfileOutcome::Loaded(profile_data))
            }
            None => Ok(ProfileOutcome::Unavailable {
                reason: "empty profile response".to_string(),
            }),
        }
    }
}

fn encode_password(raw: &str) -> Zeroizing<String> {
    Zeroizing::new(STANDARD.encode(raw.as_bytes()))
}

fn validate_auth_base_url(raw: &str) -> Result<String, AuthError> {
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

fn parse_retry_after(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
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
