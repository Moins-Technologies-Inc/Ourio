//! Opt-in Unix domain socket and JSON-RPC 2.0 automation server for Ourio.
//!
//! By default, automation is disabled (fail-closed). When enabled, [`AutomationServer::bind`]
//! validates the runtime directory, enforces `0700` directory and `0600` socket permissions,
//! verifies peer UIDs via `SO_PEERCRED`, and enforces a strict `observe` vs `control`
//! capability split using constant-time, zeroized per-session tokens.
//!
//! ```
//! use ourio_automation::{AutomationConfig, AutomationError, AutomationServer, InMemoryBackend};
//! use std::sync::Arc;
//!
//! let err = AutomationServer::bind(AutomationConfig::default(), Arc::new(InMemoryBackend::new()))
//!     .err()
//!     .expect("disabled by default");
//! assert!(matches!(err, AutomationError::Disabled));
//! ```

mod auth;
mod backend;
pub mod cli;
mod client;
mod config;
mod dispatch;
mod error;
mod protocol;
mod server;

pub use auth::{CapabilityScope, CapabilityToken, SessionTokens};
pub use backend::{
    AutomationBackend, InMemoryBackend, PaneInfo, ServerStatus, SessionInfo, TabInfo, WindowInfo,
    WorkspaceInfo,
};
pub use client::{AutomationClient, ClientError};
pub use config::{
    AutomationConfig, DEFAULT_IO_TIMEOUT, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_FRAME_BYTES,
    MAX_IO_TIMEOUT, MIN_IO_TIMEOUT, MIN_MAX_CONNECTIONS, MIN_MAX_FRAME_BYTES,
};
pub use error::AutomationError;
pub use protocol::{
    ERR_INTERNAL, ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_PARSE,
    ERR_UNAUTHORIZED, JSONRPC_VERSION, PROTOCOL_VERSION,
};
pub use server::{AutomationHandle, AutomationServer, current_euid, verify_peer_uid};
