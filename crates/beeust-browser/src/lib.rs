//! Browser control for Beeust: a vendor-neutral JSON protocol between a tool
//! server and a browser extension. See `docs/browser-protocol.md`.
//!
//! - [`host`] is the native-messaging host the browser launches; it owns a
//!   Unix socket and relays between the extension and any number of clients.
//! - [`client`] connects to those sockets from the MCP server.
//! - [`BrowserBackend`] is the seam tools are written against, so another
//!   transport (for example WebDriver BiDi) can be added without touching them.

pub mod backend;
pub mod client;
pub mod host;
pub mod proto;
pub mod wire;

pub use backend::BrowserBackend;
pub use client::Connection;
pub use proto::{Hello, PROTOCOL_VERSION, ProtoError};
