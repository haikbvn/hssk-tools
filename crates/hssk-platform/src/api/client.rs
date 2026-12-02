//! Throttled, retrying HTTP client for the `hososuckhoe.com.vn` internal API.
//!
//! Enforces sequential calls via `&mut self`, a minimum interval between requests (+jitter),
//! full-jitter exponential backoff on `429`/`5xx` and transient transport errors (honoring
//! numeric or RFC 7231 `Retry-After`), a circuit breaker after consecutive failures, and
//! interruptible waits bound to a [`CancellationToken`].

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderName, HeaderValue};
use reqwest::{Client, Method, Url};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::api::transport::ApiTransport;
use crate::auth::ProfileData;
use crate::config::Settings;
use crate::errors::HsskError;
use crate::events::{LogEvent, MessageCode};
use crate::http::{build_api_headers, build_http_client, parse_retry_after};

/// Callback invoked for client log events (such as retry backoff notifications).
pub type LogCallback = Arc<dyn Fn(LogEvent) + Send + Sync>;

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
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
            "----HsskFormBoundary{:016x}{:016x}",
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

/// Sequential, throttled HTTP client guarding the HSSK server from bursts.
pub struct ApiClient {
    http: Client,
    base_url: String,
    settings: Settings,
    token: Zeroizing<String>,
    context_headers: Vec<(HeaderName, HeaderValue)>,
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

fn push_context_header(
    headers: &mut Vec<(HeaderName, HeaderValue)>,
    name: HeaderName,
    raw: Option<&str>,
    fallback: &'static str,
) {
    let value = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| HeaderValue::from_str(s).ok())
        .unwrap_or_else(|| HeaderValue::from_static(fallback));
    headers.push((name, value));
}

impl ApiClient {
    /// Construct a new sequential [`ApiClient`].
    ///
    /// Validates `Authorization: Bearer {token}` upfront before any requests are issued.
    pub fn new(
        token: impl AsRef<str>,
        settings: Settings,
        cancel: CancellationToken,
        on_log: Option<LogCallback>,
    ) -> Result<Self, HsskError> {
        let token = Zeroizing::new(token.as_ref().to_string());
        let headers = build_api_headers(&settings, &token)?;
        let http = build_http_client(
            Some(headers),
            settings.connect_timeout,
            settings.read_timeout,
        )
        .map_err(|e| HsskError::Http(e.to_string()))?;

        let base_url = settings.base_url.trim().trim_end_matches('/').to_string();

        Ok(Self {
            http,
            base_url,
            settings,
            token,
            context_headers: Vec::new(),
            last_request: None,
            consecutive_failures: 0,
            cancel,
            on_log: on_log.unwrap_or_else(|| Arc::new(|_| {})),
        })
    }

    /// Attach authenticated facility/doctor/admin-unit context headers (`HEALTH_FACILITY_ID`,
    /// `ROLE_TYPE`, `DOCTOR_ID`, and `PER_DATA` when available) to every outbound request.
    pub fn with_profile(mut self, profile: Option<&ProfileData>) -> Self {
        self.context_headers.clear();
        if let Some(profile) = profile {
            push_context_header(
                &mut self.context_headers,
                HeaderName::from_static("health_facility_id"),
                profile.healthfacilities_id.as_deref(),
                "0",
            );
            push_context_header(
                &mut self.context_headers,
                HeaderName::from_static("role_type"),
                profile.role_type.as_deref(),
                "0",
            );
            push_context_header(
                &mut self.context_headers,
                HeaderName::from_static("doctor_id"),
                profile.doctor_id.as_deref(),
                "0",
            );
            if let Some(per_data) = profile.per_data_header()
                && let Ok(hv) = HeaderValue::from_str(&per_data)
            {
                self.context_headers
                    .push((HeaderName::from_static("per_data"), hv));
            }
        }
        self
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
        self.request(Method::GET, path, query, RequestBody::Empty)
            .await
    }

    /// Issue a sequential `POST` request. When `body` is `None`, no request body is sent
    /// (zero-byte `Content-Length: 0`, as required by the delete endpoint).
    pub async fn post(&mut self, path: &str, body: Option<&Value>) -> Result<Value, HsskError> {
        let req_body = match body {
            Some(v) => RequestBody::Json(v),
            None => RequestBody::Empty,
        };
        self.request(Method::POST, path, None, req_body).await
    }

    /// Issue a sequential `POST` request with `multipart/form-data` UTF-8 text fields.
    pub async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, HsskError> {
        self.request(Method::POST, path, None, RequestBody::MultipartText(fields))
            .await
    }

    /// Issue a sequential `PUT` request.
    pub async fn put(&mut self, path: &str, body: Option<&Value>) -> Result<Value, HsskError> {
        let req_body = match body {
            Some(v) => RequestBody::Json(v),
            None => RequestBody::Empty,
        };
        self.request(Method::PUT, path, None, req_body).await
    }

    /// Issue a sequential `DELETE` request.
    pub async fn delete(&mut self, path: &str) -> Result<Value, HsskError> {
        self.request(Method::DELETE, path, None, RequestBody::Empty)
            .await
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
        body: RequestBody<'_>,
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

        // Pre-encode multipart payload once before the retry loop so retries reuse exact bytes.
        let prepared_multipart = match body {
            RequestBody::MultipartText(fields) => Some(encode_multipart_text(fields)),
            RequestBody::Empty | RequestBody::Json(_) => None,
        };

        let mut last_detail = String::new();
        for attempt in 0..=self.settings.max_retries {
            self.throttle().await?;

            let mut req = self.http.request(method.clone(), target_url.clone());
            req = req.bearer_auth(self.token.as_str());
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
                        // `Content-Length: 0` on POST unless added explicitly (required by HSSK delete API).
                        req = req.header(CONTENT_LENGTH, "0");
                    }
                }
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

#[async_trait::async_trait]
impl ApiTransport for ApiClient {
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, HsskError> {
        let opt_query = if query.is_empty() { None } else { Some(query) };
        self.get(path, opt_query).await
    }

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError> {
        self.post(path, Some(body)).await
    }

    async fn put_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError> {
        self.put(path, Some(body)).await
    }

    async fn delete_json(&mut self, path: &str) -> Result<Value, HsskError> {
        self.delete(path).await
    }

    async fn post_empty(&mut self, path: &str) -> Result<Value, HsskError> {
        self.post(path, None).await
    }

    async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, HsskError> {
        self.post_multipart_text(path, fields).await
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}
