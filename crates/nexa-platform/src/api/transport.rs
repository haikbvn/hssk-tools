//! Async object-safe transport trait decoupling tools/jobs from HTTP client details.

use serde_json::Value;

use crate::errors::NexaError;

/// Object-safe mutable reference to a sequential [`ApiTransport`].
pub type DynTransport<'a> = &'a mut (dyn ApiTransport + Send);

#[async_trait::async_trait]
pub trait ApiTransport: Send {
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, NexaError>;
    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError>;
    async fn put_json(&mut self, path: &str, body: &Value) -> Result<Value, NexaError>;
    async fn delete_json(&mut self, path: &str) -> Result<Value, NexaError>;

    /// Issue a `POST` with an empty body (`Content-Length: 0`).
    async fn post_empty(&mut self, path: &str) -> Result<Value, NexaError> {
        self.post_json(path, &Value::Null).await
    }

    /// Issue a `POST` with `multipart/form-data` UTF-8 text fields.
    async fn post_multipart_text(
        &mut self,
        _path: &str,
        _fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        Err(NexaError::Http(
            "multipart/form-data POST is not supported by this transport".to_string(),
        ))
    }

    /// Issue a non-idempotent `POST` with `multipart/form-data` UTF-8 text fields without retrying
    /// once request bytes may have reached the server.
    async fn post_multipart_text_once(
        &mut self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Value, NexaError> {
        self.post_multipart_text(path, fields).await
    }

    fn is_cancelled(&self) -> bool;
}
