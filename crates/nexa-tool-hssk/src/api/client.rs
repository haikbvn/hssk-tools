//! HSSK-specific throttled HTTP client wrapping [`ThrottledApiClient`].

use reqwest::header::{ACCEPT, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use nexa_platform::api::client::{LogCallback, ThrottledApiClient};
use nexa_platform::api::transport::ApiTransport;
use nexa_platform::errors::NexaError;
use nexa_platform::http::{
    HeaderProfile, insert_browser_fingerprint_headers, insert_origin_and_referer,
};

use crate::auth::ProfileData;
use crate::auth::login::validate_portal_base_url;
use crate::config::HsskConfig;

/// Build default headers for [`HsskApiClient`].
///
/// Wire parity: sends `Origin` and `Referer` **only** in [`HeaderProfile::Browser`], and
/// `User-Agent: nexa/<version>` in [`HeaderProfile::Native`].
pub fn build_api_headers(config: &HsskConfig) -> Result<HeaderMap, NexaError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("*/*"));

    match config.auth_header_profile {
        HeaderProfile::Native => {
            let ua = HeaderProfile::native_user_agent();
            let ua_val = HeaderValue::from_str(&ua)
                .map_err(|e| NexaError::Http(format!("invalid user-agent header: {e}")))?;
            headers.insert(USER_AGENT, ua_val);
        }
        HeaderProfile::Browser => {
            insert_origin_and_referer(&mut headers, &config.login_url);
            insert_browser_fingerprint_headers(&mut headers);
        }
    }

    Ok(headers)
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

/// Sequential, throttled HTTP client for the `hososuckhoe.com.vn` internal API.
///
/// Delegates all rate limiting, retries, circuit breaking, cancellation, and multipart
/// `----NexaFormBoundary` encoding to [`ThrottledApiClient`].
#[derive(Debug)]
pub struct HsskApiClient {
    inner: ThrottledApiClient,
    config: HsskConfig,
}

impl HsskApiClient {
    /// Construct a new sequential [`HsskApiClient`].
    ///
    /// Enforces HTTPS for non-loopback endpoints, validates `Authorization: Bearer {token}`
    /// upfront, and marks it sensitive.
    pub fn new(
        token: impl AsRef<str>,
        config: HsskConfig,
        cancel: CancellationToken,
        on_log: Option<LogCallback>,
    ) -> Result<Self, NexaError> {
        let base_url = validate_portal_base_url(&config.base_url)?;
        let headers = build_api_headers(&config)?;
        let inner =
            ThrottledApiClient::new(&base_url, headers, config.http.clone(), cancel, on_log)?
                .with_bearer_token(token)?;

        Ok(Self { inner, config })
    }

    /// Attach authenticated facility/doctor/admin-unit context headers (`HEALTH_FACILITY_ID`,
    /// `ROLE_TYPE`, `DOCTOR_ID`, and `PER_DATA` when available) to every outbound request.
    pub fn with_profile(mut self, profile: Option<&ProfileData>) -> Self {
        let mut context_headers = Vec::new();
        if let Some(profile) = profile {
            push_context_header(
                &mut context_headers,
                HeaderName::from_static("health_facility_id"),
                profile.healthfacilities_id.as_deref(),
                "0",
            );
            push_context_header(
                &mut context_headers,
                HeaderName::from_static("role_type"),
                profile.role_type.as_deref(),
                "0",
            );
            push_context_header(
                &mut context_headers,
                HeaderName::from_static("doctor_id"),
                profile.doctor_id.as_deref(),
                "0",
            );
            if let Some(per_data) = profile.per_data_header()
                && let Ok(hv) = HeaderValue::from_str(&per_data)
            {
                context_headers.push((HeaderName::from_static("per_data"), hv));
            }
        }
        self.inner.set_context_headers(context_headers);
        self
    }

    pub fn config(&self) -> &HsskConfig {
        &self.config
    }

    pub fn inner(&self) -> &ThrottledApiClient {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut ThrottledApiClient {
        &mut self.inner
    }

    pub fn consecutive_failures(&self) -> usize {
        self.inner.consecutive_failures()
    }

    /// Issue a sequential `GET` request, optionally appending query parameters.
    pub async fn get(
        &mut self,
        path: &str,
        query: Option<&[(&str, String)]>,
    ) -> Result<Value, NexaError> {
        self.inner.get(path, query).await
    }

    /// Issue a sequential `POST` request. When `body` is `None`, no request body is sent
    /// (zero-byte `Content-Length: 0`).
    pub async fn post(&mut self, path: &str, body: Option<&Value>) -> Result<Value, NexaError> {
        self.inner.post(path, body).await
    }

    /// Issue a sequential `POST` request with `multipart/form-data` UTF-8 text fields.
    pub async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.inner.post_multipart_text(path, fields).await
    }

    /// Issue a non-idempotent sequential `POST` request with `multipart/form-data` UTF-8 text
    /// fields (no retry after bytes may have reached the server).
    pub async fn post_multipart_text_once(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.inner.post_multipart_text_once(path, fields).await
    }

    /// Issue a sequential `PUT` request.
    pub async fn put(&mut self, path: &str, body: Option<&Value>) -> Result<Value, NexaError> {
        self.inner.put(path, body).await
    }

    /// Issue a sequential `DELETE` request.
    pub async fn delete(&mut self, path: &str) -> Result<Value, NexaError> {
        self.inner.delete(path).await
    }
}

#[async_trait::async_trait]
impl ApiTransport for HsskApiClient {
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, NexaError> {
        ApiTransport::get_json(&mut self.inner, path, query).await
    }

    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        ApiTransport::post_json(&mut self.inner, path, body).await
    }

    async fn put_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError> {
        ApiTransport::put_json(&mut self.inner, path, body).await
    }

    async fn delete_json(&mut self, path: &str) -> Result<Value, NexaError> {
        ApiTransport::delete_json(&mut self.inner, path).await
    }

    async fn post_empty(&mut self, path: &str) -> Result<Value, NexaError> {
        ApiTransport::post_empty(&mut self.inner, path).await
    }

    async fn post_multipart_text(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        ApiTransport::post_multipart_text(&mut self.inner, path, fields).await
    }

    async fn post_multipart_text_once(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        ApiTransport::post_multipart_text_once(&mut self.inner, path, fields).await
    }

    fn is_cancelled(&self) -> bool {
        ApiTransport::is_cancelled(&self.inner)
    }
}
