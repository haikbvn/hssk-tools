//! Shared HTTP client construction, throttling config, header profiles, and `Retry-After` parsing.

use std::net::IpAddr;
use std::time::{Duration, SystemTime};

use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, RETRY_AFTER, USER_AGENT,
};
use reqwest::{Client, Url, redirect};

use crate::config::{env_non_empty, env_parse};

/// Per-client HTTP throttling, retry, and timeout configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpThrottleConfig {
    pub request_delay: f64,
    pub jitter: f64,
    pub max_retries: u32,
    pub backoff_base: f64,
    pub backoff_cap: f64,
    pub circuit_breaker_threshold: usize,
    pub connect_timeout: f64,
    pub read_timeout: f64,
}

impl Default for HttpThrottleConfig {
    fn default() -> Self {
        Self {
            request_delay: 1.0,
            jitter: 0.3,
            max_retries: 4,
            backoff_base: 2.0,
            backoff_cap: 30.0,
            circuit_breaker_threshold: 5,
            connect_timeout: 10.0,
            read_timeout: 30.0,
        }
    }
}

fn env_parse_finite_non_neg(key: &str) -> Option<f64> {
    env_parse::<f64>(key).filter(|v| v.is_finite() && *v >= 0.0)
}

impl HttpThrottleConfig {
    /// Load throttle overrides from `<prefix>_*` env vars, falling back to `fallback` per field.
    pub fn from_env_with_prefix(prefix: &str, fallback: &Self) -> Self {
        let p = prefix.trim_end_matches('_');
        let mut cfg = fallback.clone();

        if let Some(v) = env_parse_finite_non_neg(&format!("{p}_REQUEST_DELAY")) {
            cfg.request_delay = v;
        }
        if let Some(v) = env_parse_finite_non_neg(&format!("{p}_JITTER")) {
            cfg.jitter = v;
        }
        if let Some(v) = env_parse::<u32>(&format!("{p}_MAX_RETRIES")) {
            cfg.max_retries = v;
        }
        if let Some(v) = env_parse_finite_non_neg(&format!("{p}_BACKOFF_BASE")) {
            cfg.backoff_base = v;
        }
        if let Some(v) = env_parse_finite_non_neg(&format!("{p}_BACKOFF_CAP")) {
            cfg.backoff_cap = v;
        }
        if let Some(v) = env_parse::<usize>(&format!("{p}_CIRCUIT_BREAKER_THRESHOLD")) {
            cfg.circuit_breaker_threshold = v;
        }
        if let Some(v) = env_parse_finite_non_neg(&format!("{p}_CONNECT_TIMEOUT")) {
            cfg.connect_timeout = v;
        }
        if let Some(v) = env_parse_finite_non_neg(&format!("{p}_READ_TIMEOUT")) {
            cfg.read_timeout = v;
        }

        cfg
    }
}

/// HTTP header profile for authentication and API requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeaderProfile {
    /// Clean native client headers (`User-Agent: nexa/<version>`).
    #[default]
    Native,
    /// Browser-shaped fallback headers enabled via `*_AUTH_HEADER_PROFILE=browser`.
    Browser,
}

impl HeaderProfile {
    pub fn from_env_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "browser" => Self::Browser,
            _ => Self::Native,
        }
    }

    pub fn from_env_var(key: &str) -> Self {
        match env_non_empty(key) {
            Some(v) => Self::from_env_str(&v),
            None => Self::Native,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Browser => "browser",
        }
    }

    /// Native User-Agent value (`nexa/<version>`).
    pub fn native_user_agent() -> String {
        format!("nexa/{}", crate::crate_version())
    }
}

fn sanitize_timeout_secs(raw: f64, default_secs: f64) -> Duration {
    let secs = if raw.is_finite() && raw >= 0.0 {
        raw.max(0.1)
    } else {
        default_secs
    };
    Duration::try_from_secs_f64(secs).unwrap_or_else(|_| Duration::from_secs_f64(default_secs))
}

/// Return `true` when `url_str` parses as a URL whose host is a loopback address
/// (`localhost`, `127.0.0.0/8`, or `::1`).
pub fn is_loopback_base_url(url_str: &str) -> bool {
    let Ok(url) = Url::parse(url_str.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Build a redirect-disabled HTTP client with explicit connect and request timeouts.
pub fn build_http_client(
    default_headers: Option<HeaderMap>,
    connect_timeout_secs: f64,
    read_timeout_secs: f64,
) -> Result<Client, reqwest::Error> {
    build_http_client_for_url(
        None,
        default_headers,
        connect_timeout_secs,
        read_timeout_secs,
    )
}

/// Build a redirect-disabled HTTP client with explicit connect and request timeouts, bypassing
/// system/environment proxies strictly when `target_url` resolves to a loopback host.
pub fn build_http_client_for_url(
    target_url: Option<&str>,
    default_headers: Option<HeaderMap>,
    connect_timeout_secs: f64,
    read_timeout_secs: f64,
) -> Result<Client, reqwest::Error> {
    let defaults = HttpThrottleConfig::default();
    let connect_timeout = sanitize_timeout_secs(connect_timeout_secs, defaults.connect_timeout);
    let read_timeout = sanitize_timeout_secs(read_timeout_secs, defaults.read_timeout);

    let mut builder = Client::builder()
        .redirect(redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .timeout(read_timeout);

    if target_url.is_some_and(is_loopback_base_url) {
        builder = builder.no_proxy();
    }

    if let Some(headers) = default_headers {
        builder = builder.default_headers(headers);
    }

    builder.build()
}

/// Insert `Origin` and `Referer` headers derived from `origin_url`.
pub fn insert_origin_and_referer(headers: &mut HeaderMap, origin_url: &str) {
    let origin = origin_url.trim_end_matches('/');
    if let Ok(origin_val) = HeaderValue::from_str(origin) {
        headers.insert(ORIGIN, origin_val);
    }
    let referer = format!("{origin}/");
    if let Ok(ref_val) = HeaderValue::from_str(&referer) {
        headers.insert(REFERER, ref_val);
    }
}

/// Insert browser-shaped `User-Agent` and `sec-ch-ua*` headers.
pub fn insert_browser_fingerprint_headers(headers: &mut HeaderMap) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_loopback_base_url_detects_loopback_hosts() {
        assert!(is_loopback_base_url("http://127.0.0.1:8080"));
        assert!(is_loopback_base_url("https://127.0.0.2/api"));
        assert!(is_loopback_base_url("http://localhost:3000"));
        assert!(is_loopback_base_url("https://LOCALHOST:8443"));
        assert!(is_loopback_base_url("http://[::1]:8080"));
        assert!(is_loopback_base_url("  http://127.0.0.1:9000/v1  "));
    }

    #[test]
    fn is_loopback_base_url_rejects_non_loopback_and_invalid_urls() {
        assert!(!is_loopback_base_url("https://api.hososuckhoe.com.vn"));
        assert!(!is_loopback_base_url(
            "https://github.com/haikbvn/hssk-tools"
        ));
        assert!(!is_loopback_base_url("https://localhost.evil.com"));
        assert!(!is_loopback_base_url("http://127.0.0.1.evil.com"));
        assert!(!is_loopback_base_url("not-a-url"));
        assert!(!is_loopback_base_url(""));
    }

    #[test]
    fn build_http_client_for_url_succeeds_for_loopback_and_remote_urls() {
        assert!(build_http_client_for_url(Some("http://127.0.0.1:8080"), None, 2.0, 5.0).is_ok());
        assert!(
            build_http_client_for_url(Some("https://api.hososuckhoe.com.vn"), None, 2.0, 5.0)
                .is_ok()
        );
        assert!(build_http_client_for_url(None, None, 2.0, 5.0).is_ok());
    }
}
