//! The seam browser tools are written against. The extension transport is the
//! only implementation today; a WebDriver BiDi backend (for headless or CI
//! use) can implement the same trait later without changing any tool.

use std::future::Future;
use std::time::Duration;

use anyhow::Result;
use serde_json::Value;

use crate::client::Connection;
use crate::proto::Hello;

pub trait BrowserBackend: Send + Sync {
    /// What is on the other end, including which capabilities it has.
    fn hello(&self) -> &Hello;

    /// Call a protocol method. Failures from the browser are
    /// [`crate::ProtoError`]s inside the error.
    fn request(&self, method: &str, params: Value, timeout: Duration) -> impl Future<Output = Result<Value>> + Send;
}

impl BrowserBackend for Connection {
    fn hello(&self) -> &Hello {
        Connection::hello(self)
    }

    async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        Connection::request(self, method, params, timeout).await
    }
}
