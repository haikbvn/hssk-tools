//! Throttled, retrying HTTP client for the `hososuckhoe.com.vn` internal API.
//!
//! Enforces sequential calls via `&mut self`, a minimum interval between requests (+jitter),
//! full-jitter exponential backoff on `429`/`5xx` and transient transport errors (honoring
//! numeric or RFC 7231 `Retry-After`), a circuit breaker after consecutive failures, and
//! interruptible waits bound to a [`CancellationToken`].

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use reqwest::header::{
    ACCEPT, CONTENT_LENGTH, HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, RETRY_AFTER,
    USER_AGENT,
};
use reqwest::{Client, Method, Url, redirect};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::config::{AuthHeaderProfile, Settings};
use crate::errors::HsskError;
use crate::events::{LogEvent, MessageCode};

/// Callback invoked for client log events (such as retry backoff notifications).
pub type LogCallback = Arc<dyn Fn(LogEvent) + Send + Sync>;

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
}

/// Sequential, throttled HTTP client guarding the HSSK server from bursts.
pub struct ApiClient {
    http: Client,
    base_url: String,
    settings: Settings,
    token: Zeroizing<String>,
    last_request: Option<Instant>,
    consecutive_failures: usize,
    cancel: CancellationToken,
    on_log: LogCallback,
}

impl fmt::Debug for ApiClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiClient")
            .field("base_url", &self.base_url)
            .field("token", &"<redacted>")
            .field("consecutive_failures", &self.consecutive_failures)
            .finish()
    }
}

impl ApiClient {
    /// Construct a new sequential [`ApiClient`].
    pub fn new(
        token: impl AsRef<str>,
        settings: Settings,
        cancel: CancellationToken,
        on_log: Option<LogCallback>,
    ) -> Result<Self, HsskError> {
        let token = Zeroizing::new(token.as_ref().to_string());
        let headers = build_api_headers(&settings, &token)?;
        let connect_timeout = Duration::from_secs_f64(settings.connect_timeout.max(0.1));
        let read_timeout = Duration::from_secs_f64(settings.read_timeout.max(0.1));

        let http = Client::builder()
            .default_headers(headers)
            .redirect(redirect::Policy::none())
            .connect_timeout(connect_timeout)
            .timeout(read_timeout)
            .build()
            .map_err(|e| HsskError::Http(e.to_string()))?;

        let base_url = settings.base_url.trim().trim_end_matches('/').to_string();

        Ok(Self {
            http,
            base_url,
            settings,
            token,
            last_request: None,
            consecutive_failures: 0,
            cancel,
            on_log: on_log.unwrap_or_else(|| Arc::new(|_| {})),
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn consecutive_failures(&self) -> usize {
        self.consecutive_failures
    }

    /// Issue a sequential `GET` request, optionally appending query parameters.
    pub async fn get(
        &mut self,
        path: &str,
        query: Option<&[(&str, String)]>,
    ) -> Result<Value, HsskError> {
        self.request(Method::GET, path, query, None).await
    }

    /// Issue a sequential `POST` request. When `body` is `None`, no request body is sent
    /// (zero-byte `Content-Length: 0`, as required by the delete endpoint).
    pub async fn post(&mut self, path: &str, body: Option<&Value>) -> Result<Value, HsskError> {
        self.request(Method::POST, path, None, body).await
    }

    async fn wait_interruptible(&self, delay_secs: f64) -> Result<(), HsskError> {
        if !delay_secs.is_finite() || delay_secs <= 0.0 {
            return Ok(());
        }
        let duration = Duration::from_secs_f64(delay_secs);
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(HsskError::BatchCancelled),
            _ = tokio::time::sleep(duration) => Ok(()),
        }
    }

    async fn throttle(&mut self) -> Result<(), HsskError> {
        if let Some(last) = self.last_request {
            let elapsed = last.elapsed().as_secs_f64();
            let wait = self.settings.request_delay - elapsed;
            if wait > 0.0 {
                self.wait_interruptible(wait).await?;
            }
        }
        if self.settings.jitter > 0.0 {
            let jitter_wait = rand::random_range(0.0..=self.settings.jitter);
            if jitter_wait > 0.0 {
                self.wait_interruptible(jitter_wait).await?;
            }
        }
        self.last_request = Some(Instant::now());
        Ok(())
    }

    async fn backoff(&self, attempt: u32, retry_after: Option<f64>) -> Result<(), HsskError> {
        let delay = match retry_after {
            Some(d) if d.is_finite() => d.max(0.0),
            _ => {
                let factor = 2_f64.powi(attempt.min(30) as i32);
                let capped = (self.settings.backoff_base * factor)
                    .min(self.settings.backoff_cap)
                    .max(0.0);
                if capped > 0.0 {
                    rand::random_range(0.0..=capped)
                } else {
                    0.0
                }
            }
        };

        (self.on_log)(
            LogEvent::new(Some(MessageCode::LogRetry))
                .with("delay", format!("{delay:.1}"))
                .with("attempt", (attempt + 1).to_string()),
        );
        self.wait_interruptible(delay).await
    }

    async fn request(
        &mut self,
        method: Method,
        path: &str,
        query: Option<&[(&str, String)]>,
        body: Option<&Value>,
    ) -> Result<Value, HsskError> {
        if self.consecutive_failures >= self.settings.circuit_breaker_threshold {
            return Err(HsskError::RateLimited(format!(
                "circuit breaker open after {} consecutive failures",
                self.consecutive_failures
            )));
        }

        let raw_url = if path.starts_with('/') {
            format!("{}{path}", self.base_url)
        } else {
            format!("{}/{path}", self.base_url)
        };
        let target_url = match query {
            Some(q) if !q.is_empty() => Url::parse_with_params(&raw_url, q)
                .map_err(|e| HsskError::Http(format!("invalid query URL {raw_url}: {e}")))?,
            _ => Url::parse(&raw_url)
                .map_err(|e| HsskError::Http(format!("invalid URL {raw_url}: {e}")))?,
        };

        let mut last_detail = String::new();
        for attempt in 0..=self.settings.max_retries {
            self.throttle().await?;

            let mut req = self.http.request(method.clone(), target_url.clone());
            req = req.bearer_auth(self.token.as_str());
            if let Some(json_body) = body {
                req = req.json(json_body);
            } else if method == Method::POST {
                // `reqwest::Body::empty()` sets `is_end_stream() == true`, causing hyper H1 to omit
                // `Content-Length: 0` on POST unless added explicitly (required by HSSK delete API).
                req = req.header(CONTENT_LENGTH, "0");
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(err) => {
                    last_detail = format!("transport error: {err}");
                    if attempt < self.settings.max_retries {
                        self.backoff(attempt, None).await?;
                        continue;
                    }
                    self.consecutive_failures += 1;
                    return Err(HsskError::RateLimited(last_detail));
                }
            };

            let status = resp.status();
            let status_u16 = status.as_u16();
            let retry_after = parse_retry_after(resp.headers());

            if status_u16 == 401 {
                self.consecutive_failures = 0;
                return Err(HsskError::AuthExpired(
                    "server returned 401 — token invalid or expired".to_string(),
                ));
            }

            if is_retryable_status(status_u16) {
                last_detail = format!("HTTP {status_u16}");
                if attempt < self.settings.max_retries {
                    self.backoff(attempt, retry_after).await?;
                    continue;
                }
                self.consecutive_failures += 1;
                return Err(HsskError::RateLimited(format!(
                    "{last_detail} after {} attempts",
                    attempt + 1
                )));
            }

            let text = match resp.text().await {
                Ok(t) => t,
                Err(err) => {
                    last_detail = format!("transport error: {err}");
                    if attempt < self.settings.max_retries {
                        self.backoff(attempt, None).await?;
                        continue;
                    }
                    self.consecutive_failures += 1;
                    return Err(HsskError::RateLimited(last_detail));
                }
            };

            if status_u16 >= 400 || status.is_redirection() {
                self.consecutive_failures = 0;
                let truncated: String = text.chars().take(1000).collect();
                return Err(HsskError::ApiError {
                    message: format!("HTTP {status_u16}"),
                    status: Some(status_u16),
                    body: Some(truncated),
                });
            }

            // 2xx success
            self.consecutive_failures = 0;
            if text.is_empty() {
                return Ok(Value::Null);
            }
            return Ok(serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)));
        }

        Err(HsskError::RateLimited(if last_detail.is_empty() {
            "request failed".to_string()
        } else {
            last_detail
        }))
    }
}

fn parse_retry_after(headers: &HeaderMap) -> Option<f64> {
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

fn build_api_headers(settings: &Settings, token: &str) -> Result<HeaderMap, HsskError> {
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
            let login_origin = settings.login_url.trim_end_matches('/');
            if let Ok(origin_val) = HeaderValue::from_str(login_origin) {
                headers.insert(ORIGIN, origin_val);
            }
            let referer = format!("{login_origin}/");
            if let Ok(ref_val) = HeaderValue::from_str(&referer) {
                headers.insert(REFERER, ref_val);
            }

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
