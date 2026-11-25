//! Message types. Messages are matched on their `type` field by hand rather
//! than through one tagged enum, so unknown message types and unknown fields
//! from newer extensions are ignored instead of failing to parse.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserInfo {
    /// Lower-case family: `chrome`, `edge`, `firefox`, `safari`, …
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionInfo {
    pub id: String,
    pub version: String,
}

/// First message on every connection: what is on the other end.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub browser: BrowserInfo,
    pub extension: ExtensionInfo,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Added by the host.
    #[serde(default)]
    pub host_pid: Option<u32>,
}

impl Hello {
    /// Parse a `hello` message and check the protocol version.
    pub fn from_value(v: &Value) -> anyhow::Result<Self> {
        if v.get("type").and_then(Value::as_str) != Some("hello") {
            anyhow::bail!("expected a hello message first");
        }
        let h: Hello = serde_json::from_value(v.clone())?;
        if h.protocol != PROTOCOL_VERSION {
            anyhow::bail!("unsupported protocol version {} (this build speaks {PROTOCOL_VERSION})", h.protocol);
        }
        Ok(h)
    }

    pub fn to_value(&self) -> Value {
        let mut v = serde_json::to_value(self).unwrap_or(Value::Null);
        v["type"] = json!("hello");
        v
    }

    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtoError {
    pub code: String,
    pub message: String,
}

impl ProtoError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProtoError {}

/// Build a `request` message.
pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "type": "request", "id": id, "method": method, "params": params })
}

/// Build an error `response` message.
pub fn error_response(id: u64, code: &str, message: &str) -> Value {
    json!({ "type": "response", "id": id, "error": { "code": code, "message": message } })
}

/// Restrict a browser name to what is safe in a file name.
pub fn safe_name(name: &str) -> String {
    let s: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    if s.is_empty() { "browser".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello_json(protocol: u32) -> Value {
        json!({
            "type": "hello", "protocol": protocol,
            "browser": { "name": "chrome", "version": "1" },
            "extension": { "id": "x", "version": "0.1.0" },
            "capabilities": ["ping"], "future_field": true
        })
    }

    #[test]
    fn hello_roundtrip_ignores_unknown_fields() {
        let h = Hello::from_value(&hello_json(1)).unwrap();
        assert!(h.supports("ping") && !h.supports("tabs"));
        assert_eq!(h.to_value()["type"], "hello");
    }

    #[test]
    fn hello_rejects_other_protocol_and_types() {
        assert!(Hello::from_value(&hello_json(2)).is_err());
        assert!(Hello::from_value(&json!({ "type": "event" })).is_err());
    }

    #[test]
    fn names_are_filesystem_safe() {
        assert_eq!(safe_name("../Chrome"), "chrome");
        assert_eq!(safe_name("///"), "browser");
    }
}
