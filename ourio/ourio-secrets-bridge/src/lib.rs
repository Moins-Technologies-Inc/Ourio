//! Optional public-IPC OuroWarden secrets bridge for Ourio
//! (`org.ouro.SecretsBridge1`).
//!
//! Disabled by default (`ourowarden.ipc_enabled = false`). Provides runtime
//! capability discovery, SSH agent status queries, and user-confirmed targeted
//! auto-fill into the focused terminal pane using `zeroize`-backed transient
//! buffers without persisting or logging secret bytes.
//!
//! # Examples
//!
//! ```
//! use ourio_secrets_bridge::{
//!     OuroWardenConfig, ProviderAvailability, SecretsBridge, SecretsTransport,
//!     SecretsBridgeError,
//! };
//! use serde_json::Value;
//! use zeroize::Zeroizing;
//!
//! struct NoopTransport;
//! impl SecretsTransport for NoopTransport {
//!     fn call(
//!         &self,
//!         _id: u64,
//!         _method: &str,
//!         _params: Value,
//!     ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
//!         Err(SecretsBridgeError::ProviderUnavailable {
//!             reason: "none".to_string(),
//!         })
//!     }
//! }
//!
//! let config = OuroWardenConfig::default();
//! assert!(!config.ipc_enabled);
//!
//! let bridge = SecretsBridge::with_system_clock(config, NoopTransport);
//! assert_eq!(bridge.discover(), ProviderAvailability::Disabled);
//! ```

pub mod approval;
pub mod bridge;
pub mod config;
pub mod error;
pub mod protocol;
pub mod secret;
mod secret_json;
pub mod transport;

pub use crate::approval::{
    ApprovalRequest, ApprovalToken, ApprovalVerifier, ConsentDecision, ConsentGate,
    MAX_ITEM_HINT_CHARS, MAX_PROMPT_LABEL_CHARS, MAX_TRACKED_NONCES,
};
pub use crate::bridge::{
    AutofillReceipt, Clock, ProviderAvailability, PtySink, SecretsBridge, SystemClock,
};
pub use crate::config::{
    DEFAULT_APPROVAL_TTL_SECS, DEFAULT_IO_TIMEOUT_SECS, MAX_APPROVAL_TTL_SECS, MAX_IO_TIMEOUT_SECS,
    OuroWardenConfig,
};
pub use crate::error::SecretsBridgeError;
pub use crate::protocol::{
    Capabilities, Capability, MAX_METADATA_CHARS, MAX_NONCE_LEN, METHOD_DISCOVER,
    METHOD_REQUEST_SECRET, METHOD_SSH_AGENT_STATUS, PROTOCOL_INTERFACE, PROTOCOL_VERSION, PaneId,
    RequestNonce, SecretPromptRequest, SecretPromptResponse, SshAgentState, SshAgentStatus,
};
pub use crate::secret::{
    DEFAULT_MAX_PAYLOAD_BYTES, SanitizationPolicy, SecretBytes, SecretText, sanitize_for_pty,
};
pub use crate::transport::{MAX_RPC_RESPONSE_BYTES, SecretsTransport, UnixSocketTransport};
