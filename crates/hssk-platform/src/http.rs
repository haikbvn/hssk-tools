//! Shared HTTP client construction, header profiles, and `Retry-After` parsing.

use std::time::{Duration, SystemTime};

use reqwest::header::{
    ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, RETRY_AFTER,
    USER_AGENT,
};
use reqwest::{Client, redirect};

use crate::config::Settings;
use crate::errors::{AuthError, HsskError};

/// HTTP header profile for authentication and API requests.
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

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Browser => "browser",
        }
    }
}

/// Build a redirect-disabled HTTP client with explicit connect and request timeouts.
pub fn build_http_client(
    default_headers: Option<HeaderMap>,
    connect_timeout_secs: f64,
    read_timeout_secs: f64,
) -> Result<Client, reqwest::Error> {
    let connect_timeout = Duration::from_secs_f64(connect_timeout_secs.max(0.1));
    let read_timeout = Duration::from_secs_f64(read_timeout_secs.max(0.1));

    let mut builder = Client::builder()
        .redirect(redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .timeout(read_timeout);

    if let Some(headers) = default_headers {
        builder = builder.default_headers(headers);
    }

    builder.build()
}

/// Build headers for HSSK auth/profile endpoints.
///
/// Wire parity: sends `Origin` and `Referer` in **both** [`AuthHeaderProfile::Native`] and
/// [`AuthHeaderProfile::Browser`].
pub fn build_auth_headers(settings: &Settings) -> Result<HeaderMap, AuthError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/plain, */*"),
    );
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    insert_origin_and_referer(&mut headers, &settings.login_url);

    match settings.auth_header_profile {
        AuthHeaderProfile::Native => {
            let ua = format!("hssk-tools/{}", crate::crate_version());
            let ua_val = HeaderValue::from_str(&ua).map_err(|err| AuthError::Network {
                detail: err.to_string(),
            })?;
            headers.insert(USER_AGENT, ua_val);
        }
        AuthHeaderProfile::Browser => {
            insert_browser_fingerprint_headers(&mut headers);
        }
    }

    Ok(headers)
}

/// Build default headers for [`crate::api::client::ApiClient`].
///
/// Wire parity: validates `Bearer {token}` upfront as a valid HTTP header value, and sends
/// `Origin` and `Referer` **only** in [`AuthHeaderProfile::Browser`].
pub fn build_api_headers(settings: &Settings, token: &str) -> Result<HeaderMap, HsskError> {
    let mut headers = HeaderMap::new();
    let mut auth_val = HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|e| HsskError::Http(format!("invalid authorization header: {e}")))?;
    auth_val.set_sensitive(true);
    let _ = auth_val;
    headers.insert(ACCEPT, HeaderValue::from_static("*/*"));

    match settings.auth_header_profile {
        AuthHeaderProfile::Native => {
            let ua = format!("hssk-tools/{}", crate::crate_version());
            let ua_val = HeaderValue::from_str(&ua)
                .map_err(|e| HsskError::Http(format!("invalid user-agent header: {e}")))?;
            headers.insert(USER_AGENT, ua_val);
        }
        AuthHeaderProfile::Browser => {
            insert_origin_and_referer(&mut headers, &settings.login_url);
            insert_browser_fingerprint_headers(&mut headers);
        }
    }

    Ok(headers)
}

fn insert_origin_and_referer(headers: &mut HeaderMap, login_url: &str) {
    let login_origin = login_url.trim_end_matches('/');
    if let Ok(origin_val) = HeaderValue::from_str(login_origin) {
        headers.insert(ORIGIN, origin_val);
    }
    let referer = format!("{login_origin}/");
    if let Ok(ref_val) = HeaderValue::from_str(&referer) {
        headers.insert(REFERER, ref_val);
    }
}

fn insert_browser_fingerprint_headers(headers: &mut HeaderMap) {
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

/// Parse numeric or RFC 7231 HTTP-date `Retry-After` into non-negative seconds.
pub fn parse_retry_after(headers: &HeaderMap) -> Option<f64> {
    let raw = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(secs) = raw.parse::<f64>()
        && secs.is_finite()
    {
        return Some(secs.max(0.0));
    }
    if let Ok(then) = httpdate::parse_http_date(raw) {
        let delay = match then.duration_since(SystemTime::now()) {
            Ok(d) => d.as_secs_f64(),
            Err(_) => 0.0,
        };
        return Some(delay.max(0.0));
    }
    None
}

/// Parse `Retry-After` as whole seconds rounded up via ceiling.
pub fn parse_retry_after_secs(headers: &HeaderMap) -> Option<u64> {
    parse_retry_after(headers).map(|s| s.ceil() as u64)
}
