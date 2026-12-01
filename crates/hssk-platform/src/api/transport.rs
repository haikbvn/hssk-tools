//! Async object-safe transport trait decoupling modules/jobs from HTTP client details.

use serde_json::Value;

use crate::errors::HsskError;

/// Object-safe mutable reference to a sequential [`ApiTransport`].
pub type DynTransport<'a> = &'a mut (dyn ApiTransport + Send);

#[async_trait::async_trait]
pub trait ApiTransport: Send {
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, HsskError>;
    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError>;
    async fn put_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError>;
    async fn delete_json(&mut self, path: &str) -> Result<Value, HsskError>;

    /// Issue a `POST` with an empty body (`Content-Length: 0`), required by legacy endpoints
    /// such as HSSK record deletion.
    async fn post_empty(&mut self, path: &str) -> Result<Value, HsskError> {
        self.post_json(path, &Value::Null).await
    }

    /// Issue a `POST` with `multipart/form-data` UTF-8 text fields (e.g. `"dto"` JSON part).
    async fn post_multipart_text(
        &mut self,
        _path: &str,
        _fields: &[(&str, String)],
    ) -> Result<Value, HsskError> {
        Err(HsskError::Http(
            "multipart/form-data POST is not supported by this transport".to_string(),
        ))
    }

    fn is_cancelled(&self) -> bool;
}
