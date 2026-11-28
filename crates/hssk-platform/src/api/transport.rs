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

    fn is_cancelled(&self) -> bool;
}
