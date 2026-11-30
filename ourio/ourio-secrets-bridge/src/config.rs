//! Configuration model for the optional OuroWarden secrets bridge.

use std::path::{Component, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::SecretsBridgeError;
use crate::secret::{DEFAULT_MAX_PAYLOAD_BYTES, SanitizationPolicy};
use crate::transport::MAX_RPC_RESPONSE_BYTES;

/// Default I/O timeout for synchronous IPC calls.
pub const DEFAULT_IO_TIMEOUT_SECS: u64 = 5;

/// Maximum permitted I/O timeout (in seconds) for synchronous IPC calls.
pub const MAX_IO_TIMEOUT_SECS: u64 = 60;

/// Default lifetime (in seconds) of a user confirmation approval token.
pub const DEFAULT_APPROVAL_TTL_SECS: u64 = 30;

/// Maximum permitted lifetime (in seconds) of a user confirmation approval
/// token.
pub const MAX_APPROVAL_TTL_SECS: u64 = 300;

/// Configuration for the optional OuroWarden IPC bridge (`ourowarden.*`).
///
/// Disabled by default (`ipc_enabled = false`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OuroWardenConfig {
    /// Master switch (`ourowarden.ipc_enabled`). Defaults to `false`.
    pub ipc_enabled: bool,
    /// Optional Unix domain socket path for `org.ouro.SecretsBridge1` JSON-RPC.
    pub socket_path: Option<PathBuf>,
    /// Synchronous I/O timeout for IPC requests.
    pub io_timeout: Duration,
    /// Time-to-live for user confirmation tokens.
    pub approval_ttl: Duration,
    /// Maximum secret payload size (in bytes) accepted for PTY auto-fill.
    pub max_payload_bytes: usize,
    /// Whether newlines (`\n`/`\r`) are permitted in auto-fill payloads.
    pub allow_newlines_in_autofill: bool,
    /// Whether tabs (`\t`) are permitted in auto-fill payloads.
    pub allow_tab_in_autofill: bool,
}

impl Default for OuroWardenConfig {
    fn default() -> Self {
        Self {
            ipc_enabled: false,
            socket_path: None,
            io_timeout: Duration::from_secs(DEFAULT_IO_TIMEOUT_SECS),
            approval_ttl: Duration::from_secs(DEFAULT_APPROVAL_TTL_SECS),
            max_payload_bytes: DEFAULT_MAX_PAYLOAD_BYTES,
            allow_newlines_in_autofill: false,
            allow_tab_in_autofill: false,
        }
    }
}

impl OuroWardenConfig {
    /// Validates timeout, TTL, and payload size bounds.
    ///
    /// # Errors
    ///
    /// Returns [`SecretsBridgeError::InvalidConfig`] if `io_timeout`,
    /// `approval_ttl`, or `max_payload_bytes` is zero or exceeds its upper
    /// bound.
    pub fn validate(&self) -> Result<(), SecretsBridgeError> {
        if self.io_timeout.is_zero() || self.io_timeout > Duration::from_secs(MAX_IO_TIMEOUT_SECS) {
            return Err(SecretsBridgeError::InvalidConfig {
                reason: "io_timeout must be non-zero and at most 60 seconds",
            });
        }
        if self.approval_ttl.is_zero()
            || self.approval_ttl > Duration::from_secs(MAX_APPROVAL_TTL_SECS)
        {
            return Err(SecretsBridgeError::InvalidConfig {
                reason: "approval_ttl must be non-zero and at most 300 seconds",
            });
        }
        if self.max_payload_bytes == 0 || self.max_payload_bytes > MAX_RPC_RESPONSE_BYTES {
            return Err(SecretsBridgeError::InvalidConfig {
                reason: "max_payload_bytes must be between 1 and MAX_RPC_RESPONSE_BYTES",
            });
        }
        if let Some(ref path) = self.socket_path {
            if !path.is_absolute() {
                return Err(SecretsBridgeError::InvalidConfig {
                    reason: "socket_path must be an absolute path",
                });
            }
            if path.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err(SecretsBridgeError::InvalidConfig {
                    reason: "socket_path must not contain '..'",
                });
            }
        }
        Ok(())
    }

    /// Builds the [`SanitizationPolicy`] derived from this configuration.
    #[must_use]
    pub fn sanitization_policy(&self) -> SanitizationPolicy {
        SanitizationPolicy {
            max_bytes: self.max_payload_bytes,
            allow_newlines: self.allow_newlines_in_autofill,
            allow_tab: self.allow_tab_in_autofill,
        }
    }
}
