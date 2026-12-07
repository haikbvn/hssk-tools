//! Portal-agnostic throttled, retrying HTTP client.
//!
//! Enforces sequential calls via `&mut self`, a minimum interval between requests (+jitter),
//! full-jitter exponential backoff on `429`/`5xx` and transient transport errors (honoring
//! numeric or RFC 7231 `Retry-After`), a circuit breaker after consecutive failures, and
//! interruptible waits bound to a [`CancellationToken`].

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{
    AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue,
};
use reqwest::{Client, Method, Url};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::api::transport::ApiTransport;
use crate::errors::NexaError;
use crate::events::{LogEvent, MessageCode, Msg};
use crate::http::{HttpThrottleConfig, build_http_client_for_url, parse_retry_after};

/// Callback invoked for client log events (such as retry backoff notifications).
pub type LogCallback = Arc<dyn Fn(LogEvent) + Send + Sync>;

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetryPolicy {
    Idempotent,
    NonIdempotentWrite,
}

fn uncertain_outcome(detail: String) -> NexaError {
    NexaError::UncertainOutcome {
        message: detail.clone(),
        msg: Some(Msg::new(MessageCode::RowUncertainOutcome).with_detail(detail)),
    }
}

enum RequestBody<'a> {
    Empty,
    Json(&'a Value),
    MultipartText(&'a [(&'a str, String)]),
}

/// Encode UTF-8 text fields as an RFC 7578 `multipart/form-data` payload matching browser
/// `FormData.append(name, string)` verbatim.
fn encode_multipart_text(fields: &[(&str, String)]) -> (String, Vec<u8>) {
    let boundary = loop {
        let candidate = format!(
            "----NexaFormBoundary{:016x}{:016x}",
            rand::random::<u64>(),
            rand::random::<u64>()
        );
        if !fields
            .iter()
            .any(|(name, value)| name.contains(&candidate) || value.contains(&candidate))
        {
            break candidate;
        }
    };

    let mut bytes = Vec::new();
    for (name, value) in fields {
        let safe_name: String = name
            .chars()
            .filter(|c| !matches!(c, '\r' | '\n' | '"'))
            .collect();
        bytes.extend_from_slice(b"--");
        bytes.extend_from_slice(boundary.as_bytes());
        bytes.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        bytes.extend_from_slice(safe_name.as_bytes());
        bytes.extend_from_slice(b"\"\r\n\r\n");
        bytes.extend_from_slice(value.as_bytes());
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(b"--");
    bytes.extend_from_slice(boundary.as_bytes());
    bytes.extend_from_slice(b"--\r\n");

    (format!("multipart/form-data; boundary={boundary}"), bytes)
}

/// Generic sequential, throttled HTTP client guarding external portals from bursts.
pub struct ThrottledApiClient {
    http: Client,
    base_url: String,
    throttle: HttpThrottleConfig,
    auth_header: Option<(HeaderName, Zeroizing<String>)>,
    context_headers: Vec<(HeaderName, HeaderValue)>,
    last_request: Option<Instant>,
    consecutive_failures: usize,
    cancel: CancellationToken,
    on_log: LogCallback,
}

impl fmt::Debug for ThrottledApiClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThrottledApiClient")
            .field("base_url", &self.base_url)
            .field(
                "auth_header",
                &self
                    .auth_header
                    .as_ref()
                    .map(|(n, _)| format!("{n}: <redacted>")),
            )
            .field("consecutive_failures", &self.consecutive_failures)
            .finish()
    }
}

impl ThrottledApiClient {
    /// Construct a new sequential [`ThrottledApiClient`].
    pub fn new(
        base_url: impl AsRef<str>,
        default_headers: HeaderMap,
        throttle: HttpThrottleConfig,
        cancel: CancellationToken,
        on_log: Option<LogCallback>,
    ) -> Result<Self, NexaError> {
        let base_url = base_url.as_ref().trim().trim_end_matches('/').to_string();

        let http = build_http_client_for_url(
            Some(&base_url),
            Some(default_headers),
            throttle.connect_timeout,
            throttle.read_timeout,
        )
        .map_err(|e| NexaError::Http(e.to_string()))?;

        Ok(Self {
            http,
            base_url,
            throttle,
            auth_header: None,
            context_headers: Vec::new(),
            last_request: None,
            consecutive_failures: 0,
            cancel,
            on_log: on_log.unwrap_or_else(|| Arc::new(|_| {})),
        })
    }

    /// Configure a `Bearer <token>` `Authorization` header, validated upfront as a valid HTTP
    /// header value.
    pub fn with_bearer_token(self, token: impl AsRef<str>) -> Result<Self, NexaError> {
        self.with_auth_header(AUTHORIZATION, format!("Bearer {}", token.as_ref()))
    }

    /// Configure an arbitrary sensitive authentication header (`name`, `value`), validated upfront.
    pub fn with_auth_header(
        mut self,
        name: HeaderName,
        value: impl Into<String>,
    ) -> Result<Self, NexaError> {
        let secret = Zeroizing::new(value.into());
        let mut hv = HeaderValue::from_str(secret.as_str())
            .map_err(|e| NexaError::Http(format!("invalid authorization header: {e}")))?;
        hv.set_sensitive(true);
        let _ = hv;
        self.auth_header = Some((name, secret));
        Ok(self)
    }

    /// Clear any configured sensitive authentication header.
    pub fn clear_auth_header(mut self) -> Self {
        self.auth_header = None;
        self
    }

    /// Attach tool-specific context headers to every outbound request.
    pub fn with_context_headers(mut self, headers: Vec<(HeaderName, HeaderValue)>) -> Self {
        self.context_headers = headers;
        self
    }

    /// Replace tool-specific context headers in place.
    pub fn set_context_headers(&mut self, headers: Vec<(HeaderName, HeaderValue)>) {
        self.context_headers = headers;
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn throttle_config(&self) -> &HttpThrottleConfig {
        &self.throttle
    }

    pub fn consecutive_failures(&self) -> usize {
        self.consecutive_failures
    }

    /// Issue a sequential `GET` request, optionally appending query parameters.
    pub async fn get(
        &mut self,
        path: &str,
        query: Option<&[(&str, String)]>,
    ) -> Result<Value, NexaError> {
        self.request(
            Method::GET,
            path,
            query,
            RequestBody::Empty,
            RetryPolicy::Idempotent,
        )
        .await
    }

    /// Issue a sequential `POST` request. When `body` is `None`, no request body is sent
    /// (zero-byte `Content-Length: 0`).
    pub async fn post(&mut self, path: &str, body: Option<&Value>) -> Result<Value, NexaError> {
        let req_body = match body {
            Some(v) => RequestBody::Json(v),
            None => RequestBody::Empty,
        };
        self.request(Method::POST, path, None, req_body, RetryPolicy::Idempotent)
            .await
    }

    /// Issue a sequential `POST` request with `multipart/form-data` UTF-8 text fields.
    pub async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.request(
            Method::POST,
            path,
            None,
            RequestBody::MultipartText(fields),
            RetryPolicy::Idempotent,
        )
        .await
    }

    /// Issue a non-idempotent sequential `POST` with `multipart/form-data` UTF-8 text fields.
    ///
    /// Retries only on `429` or pre-send `is_connect()` failures; any post-connect transport
    /// failure, `5xx`, or response-body read error returns [`NexaError::UncertainOutcome`]
    /// immediately without retrying.
    pub async fn post_multipart_text_once(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.request(
            Method::POST,
            path,
            None,
            RequestBody::MultipartText(fields),
            RetryPolicy::NonIdempotentWrite,
        )
        .await
    }

    /// Issue a sequential `PUT` request.
    pub async fn put(&mut self, path: &str, body: Option<&Value>) -> Result<Value, NexaError> {
        let req_body = match body {
            Some(v) => RequestBody::Json(v),
            None => RequestBody::Empty,
        };
        self.request(Method::PUT, path, None, req_body, RetryPolicy::Idempotent)
            .await
    }

    /// Issue a sequential `DELETE` request.
    pub async fn delete(&mut self, path: &str) -> Result<Value, NexaError> {
        self.request(
            Method::DELETE,
            path,
            None,
            RequestBody::Empty,
            RetryPolicy::Idempotent,
        )
        .await
    }

    async fn wait_interruptible(&self, delay_secs: f64) -> Result<(), NexaError> {
        if !delay_secs.is_finite() || delay_secs <= 0.0 {
            return Ok(());
        }
        let Ok(duration) = Duration::try_from_secs_f64(delay_secs.min(3600.0)) else {
            return Ok(());
        };
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(NexaError::BatchCancelled),
            _ = tokio::time::sleep(duration) => Ok(()),
        }
    }

    async fn throttle(&mut self) -> Result<(), NexaError> {
        if let Some(last) = self.last_request {
            let elapsed = last.elapsed().as_secs_f64();
            let request_delay =
                if self.throttle.request_delay.is_finite() && self.throttle.request_delay >= 0.0 {
                    self.throttle.request_delay
                } else {
                    0.0
                };
            let wait = request_delay - elapsed;
            if wait > 0.0 {
                self.wait_interruptible(wait).await?;
            }
        }
        let jitter = self.throttle.jitter;
        if jitter.is_finite() && jitter > 0.0 {
            let jitter_wait = rand::random_range(0.0..=jitter);
            if jitter_wait > 0.0 {
                self.wait_interruptible(jitter_wait).await?;
            }
        }
        self.last_request = Some(Instant::now());
        Ok(())
    }

    async fn backoff(&self, attempt: u32, retry_after: Option<f64>) -> Result<(), NexaError> {
        let defaults = HttpThrottleConfig::default();
        let backoff_base =
            if self.throttle.backoff_base.is_finite() && self.throttle.backoff_base >= 0.0 {
                self.throttle.backoff_base
            } else {
                defaults.backoff_base
            };
        let backoff_cap =
            if self.throttle.backoff_cap.is_finite() && self.throttle.backoff_cap >= 0.0 {
                self.throttle.backoff_cap
            } else {
                defaults.backoff_cap
            };

        let delay = match retry_after {
            Some(d) if d.is_finite() && d >= 0.0 => d.min(backoff_cap.max(300.0)),
            _ => {
                let factor = 2_f64.powi(attempt.min(30) as i32);
                let capped = (backoff_base * factor).min(backoff_cap).max(0.0);
                if capped.is_finite() && capped > 0.0 {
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
        body: RequestBody<'_>,
        policy: RetryPolicy,
    ) -> Result<Value, NexaError> {
        if self.consecutive_failures >= self.throttle.circuit_breaker_threshold {
            return Err(NexaError::RateLimited(format!(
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
                .map_err(|e| NexaError::Http(format!("invalid query URL {raw_url}: {e}")))?,
            _ => Url::parse(&raw_url)
                .map_err(|e| NexaError::Http(format!("invalid URL {raw_url}: {e}")))?,
        };

        // Pre-encode multipart payload once before the retry loop so retries reuse exact bytes.
        let prepared_multipart = match body {
            RequestBody::MultipartText(fields) => Some(encode_multipart_text(fields)),
            RequestBody::Empty | RequestBody::Json(_) => None,
        };

        let mut last_detail = String::new();
        for attempt in 0..=self.throttle.max_retries {
            self.throttle().await?;

            let mut req = self.http.request(method.clone(), target_url.clone());
            if let Some((name, secret)) = &self.auth_header {
                let mut hv = HeaderValue::from_str(secret.as_str())
                    .map_err(|e| NexaError::Http(format!("invalid authorization header: {e}")))?;
                hv.set_sensitive(true);
                req = req.header(name.clone(), hv);
            }
            for (name, value) in &self.context_headers {
                req = req.header(name, value);
            }
            match body {
                RequestBody::Json(json_body) => {
                    req = req.json(json_body);
                }
                RequestBody::MultipartText(_) => {
                    if let Some((content_type, bytes)) = prepared_multipart.as_ref() {
                        req = req
                            .header(CONTENT_TYPE, content_type.as_str())
                            .body(bytes.clone());
                    }
                }
                RequestBody::Empty => {
                    if method == Method::POST || method == Method::PUT {
                        // `reqwest::Body::empty()` sets `is_end_stream() == true`, causing hyper H1 to omit
                        // `Content-Length: 0` on POST unless added explicitly.
                        req = req.header(CONTENT_LENGTH, "0");
                    }
                }
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(err) => {
                    last_detail = format!("transport error: {err}");
                    if policy == RetryPolicy::NonIdempotentWrite && !err.is_connect() {
                        self.consecutive_failures += 1;
                        return Err(uncertain_outcome(last_detail));
                    }
                    if attempt < self.throttle.max_retries {
                        self.backoff(attempt, None).await?;
                        continue;
                    }
                    self.consecutive_failures += 1;
                    return Err(NexaError::RateLimited(last_detail));
                }
            };

            let status = resp.status();
            let status_u16 = status.as_u16();
            let retry_after = parse_retry_after(resp.headers());

            if status_u16 == 401 {
                self.consecutive_failures = 0;
                return Err(NexaError::AuthExpired(
                    "server returned 401 — token invalid or expired".to_string(),
                ));
            }

            if policy == RetryPolicy::NonIdempotentWrite && (500..=599).contains(&status_u16) {
                self.consecutive_failures += 1;
                return Err(uncertain_outcome(format!("HTTP {status_u16}")));
            }

            let should_retry_status = match policy {
                RetryPolicy::Idempotent => is_retryable_status(status_u16),
                RetryPolicy::NonIdempotentWrite => status_u16 == 429,
            };
            if should_retry_status {
                last_detail = format!("HTTP {status_u16}");
                if attempt < self.throttle.max_retries {
                    self.backoff(attempt, retry_after).await?;
                    continue;
                }
                self.consecutive_failures += 1;
                return Err(NexaError::RateLimited(format!(
                    "{last_detail} after {} attempts",
                    attempt + 1
                )));
            }

            let text = match resp.text().await {
                Ok(t) => t,
                Err(err) => {
                    last_detail = format!("transport error: {err}");
                    if policy == RetryPolicy::NonIdempotentWrite {
                        self.consecutive_failures += 1;
                        return Err(uncertain_outcome(last_detail));
                    }
                    if attempt < self.throttle.max_retries {
                        self.backoff(attempt, None).await?;
                        continue;
                    }
                    self.consecutive_failures += 1;
                    return Err(NexaError::RateLimited(last_detail));
                }
            };

            if status_u16 >= 400 || status.is_redirection() {
                self.consecutive_failures = 0;
                let truncated: String = text.chars().take(1000).collect();
                return Err(NexaError::ApiError {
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

        Err(NexaError::RateLimited(if last_detail.is_empty() {
            "request failed".to_string()
        } else {
            last_detail
        }))
    }
}

#[async_trait::async_trait]
impl ApiTransport for ThrottledApiClient {
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, NexaError> {
        let opt_query = if query.is_empty() { None } else { Some(query) };
        self.get(path, opt_query).await
    }

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        self.post(path, Some(body)).await
    }

    async fn put_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        self.put(path, Some(body)).await
    }

    async fn delete_json(&mut self, path: &str) -> Result<Value, NexaError> {
        self.delete(path).await
    }

    async fn post_empty(&mut self, path: &str) -> Result<Value, NexaError> {
        self.post(path, None).await
    }

    async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.post_multipart_text(path, fields).await
    }

    async fn post_multipart_text_once(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.post_multipart_text_once(path, fields).await
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}
