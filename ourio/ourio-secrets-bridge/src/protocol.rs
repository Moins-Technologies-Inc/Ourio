//! Public versioned capability protocol (`org.ouro.SecretsBridge1`).

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::SecretsBridgeError;
use crate::secret::{SecretBytes, sanitize_metadata};
use crate::secret_json::decode_secret_json_rpc;

/// Public IPC interface name for version 1 of the Ouro secrets bridge.
pub const PROTOCOL_INTERFACE: &str = "org.ouro.SecretsBridge1";

/// Protocol version number corresponding to [`PROTOCOL_INTERFACE`].
pub const PROTOCOL_VERSION: u32 = 1;

/// JSON-RPC method name for runtime capability discovery.
pub const METHOD_DISCOVER: &str = "org.ouro.SecretsBridge1.Discover";

/// JSON-RPC method name for querying SSH agent status.
pub const METHOD_SSH_AGENT_STATUS: &str = "org.ouro.SecretsBridge1.SshAgentStatus";

/// JSON-RPC method name for requesting a user-confirmed secret.
pub const METHOD_REQUEST_SECRET: &str = concat!("org.ouro.SecretsBridge1.", "RequestSecret");

/// Maximum accepted length of a [`RequestNonce`].
pub const MAX_NONCE_LEN: usize = 128;

/// Maximum sanitized length (in scalar values) for provider metadata strings.
pub const MAX_METADATA_CHARS: usize = 64;

const MAX_ERROR_MESSAGE_CHARS: usize = 256;

/// Optional capabilities advertised by a secrets bridge provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Provider can report SSH agent lock/key status.
    SshAgentStatus,
    /// Provider can prompt the user for a secret on demand.
    SecretPrompt,
    /// Provider supports targeted auto-fill into a focused terminal pane.
    AutoFill,
}

/// Capabilities reported by a provider in response to [`METHOD_DISCOVER`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// Interface name (must equal [`PROTOCOL_INTERFACE`]).
    pub interface: String,
    /// Protocol version (must equal [`PROTOCOL_VERSION`]).
    pub version: u32,
    /// Human-readable provider identifier (non-sensitive metadata).
    pub provider_name: String,
    /// Set of supported optional capabilities.
    pub supported: BTreeSet<Capability>,
}

impl Capabilities {
    /// Returns `true` if the provider advertises `capability`.
    #[must_use]
    pub fn supports(&self, capability: Capability) -> bool {
        self.supported.contains(&capability)
    }

    /// Validates that the reported interface and version match
    /// [`PROTOCOL_INTERFACE`] and [`PROTOCOL_VERSION`].
    ///
    /// Untrusted `interface` values are sanitized and length-capped before
    /// formatting [`SecretsBridgeError::ProtocolMismatch`].
    ///
    /// # Errors
    ///
    /// Returns [`SecretsBridgeError::ProtocolMismatch`] if the interface or
    /// version does not match.
    pub fn validate_protocol(&self) -> Result<(), SecretsBridgeError> {
        if self.interface != PROTOCOL_INTERFACE || self.version != PROTOCOL_VERSION {
            let safe_iface = sanitize_metadata(&self.interface, MAX_METADATA_CHARS);
            return Err(SecretsBridgeError::ProtocolMismatch {
                expected: format!("{PROTOCOL_INTERFACE} v{PROTOCOL_VERSION}"),
                actual: format!("{safe_iface} v{}", self.version),
            });
        }
        Ok(())
    }

    /// Sanitizes and length-caps `provider_name` for safe logging and display.
    pub(crate) fn sanitize_metadata_fields(&mut self) {
        self.provider_name = sanitize_metadata(&self.provider_name, MAX_METADATA_CHARS);
    }
}

/// High-level state of the SSH agent managed or observed by the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshAgentState {
    /// No SSH agent is running or reachable.
    Unavailable,
    /// SSH agent is running but currently locked.
    Locked,
    /// SSH agent is unlocked and ready to sign.
    Unlocked,
}

/// Snapshot of SSH agent status returned by [`METHOD_SSH_AGENT_STATUS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshAgentStatus {
    /// Current lock/availability state.
    pub state: SshAgentState,
    /// Number of loaded SSH identities (non-sensitive count).
    pub key_count: usize,
    /// Whether the SSH agent socket is present.
    pub socket_present: bool,
}

/// Opaque identifier for a terminal pane targeted by auto-fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneId(pub u64);

impl fmt::Display for PaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "pane#{}", self.0)
    }
}

/// Validated per-request nonce binding a secret request to user confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct RequestNonce(String);

impl RequestNonce {
    /// Constructs a validated [`RequestNonce`].
    ///
    /// Nonces must be non-empty, at most [`MAX_NONCE_LEN`] bytes, and consist
    /// solely of ASCII alphanumeric characters, `-`, or `_`.
    ///
    /// # Errors
    ///
    /// Returns [`SecretsBridgeError::InvalidNonce`] if validation fails.
    pub fn new(value: impl Into<String>) -> Result<Self, SecretsBridgeError> {
        let value = value.into();
        if value.is_empty() {
            return Err(SecretsBridgeError::InvalidNonce {
                reason: "nonce must not be empty",
            });
        }
        if value.len() > MAX_NONCE_LEN {
            return Err(SecretsBridgeError::InvalidNonce {
                reason: "nonce exceeds maximum length",
            });
        }
        if !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(SecretsBridgeError::InvalidNonce {
                reason: "nonce must contain only ASCII alphanumeric, '-', or '_'",
            });
        }
        Ok(Self(value))
    }

    /// Returns the nonce string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<String> for RequestNonce {
    type Error = SecretsBridgeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Request sent to the provider to prompt the user for a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretPromptRequest {
    /// Unique nonce binding this request to a single user confirmation.
    pub nonce: RequestNonce,
    /// Focused terminal pane that will receive the auto-filled bytes.
    pub pane_id: PaneId,
    /// Short non-sensitive label shown in the confirmation prompt.
    pub prompt_label: String,
    /// Optional non-sensitive item hint (for example, alias or profile name).
    pub item_hint: Option<String>,
}

/// Redacted response holding transient secret bytes returned by the provider.
pub struct SecretPromptResponse {
    secret: SecretBytes,
}

impl SecretPromptResponse {
    /// Wraps a [`SecretBytes`] payload.
    #[must_use]
    pub fn new(secret: SecretBytes) -> Self {
        Self { secret }
    }

    /// Consumes the response and returns the underlying [`SecretBytes`].
    #[must_use]
    pub fn into_secret(self) -> SecretBytes {
        self.secret
    }
}

impl fmt::Debug for SecretPromptResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretPromptResponse")
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

/// Internal JSON-RPC 2.0 response envelope.
#[derive(Deserialize)]
pub(crate) struct RpcResponseEnvelope<T> {
    pub(crate) jsonrpc: String,
    pub(crate) id: Option<u64>,
    pub(crate) result: Option<T>,
    pub(crate) error: Option<RpcErrorObject>,
}

/// Internal JSON-RPC 2.0 error object.
#[derive(Deserialize)]
pub(crate) struct RpcErrorObject {
    pub(crate) code: i32,
    pub(crate) message: String,
}

/// Decodes a standard JSON-RPC 2.0 result from a zeroizing raw byte buffer,
/// validating `jsonrpc == "2.0"`, expected request `id`, and mutual exclusion
/// of `result` and `error`.
pub(crate) fn decode_rpc_result<T: for<'de> Deserialize<'de>>(
    raw: Zeroizing<Vec<u8>>,
    expected_id: u64,
) -> Result<T, SecretsBridgeError> {
    let envelope: RpcResponseEnvelope<T> =
        serde_json::from_slice(raw.as_slice()).map_err(|_| SecretsBridgeError::ProtocolError {
            code: -32700,
            message: "malformed JSON-RPC response".to_string(),
        })?;
    if envelope.jsonrpc != "2.0" {
        return Err(SecretsBridgeError::ProtocolError {
            code: -32600,
            message: "invalid JSON-RPC version".to_string(),
        });
    }
    if envelope.id != Some(expected_id) {
        return Err(SecretsBridgeError::ProtocolError {
            code: -32600,
            message: "JSON-RPC response id mismatch".to_string(),
        });
    }
    if envelope.result.is_some() == envelope.error.is_some() {
        return Err(SecretsBridgeError::ProtocolError {
            code: -32600,
            message: "JSON-RPC response must contain exactly one of result or error".to_string(),
        });
    }
    if let Some(err) = envelope.error {
        return Err(SecretsBridgeError::ProtocolError {
            code: err.code,
            message: sanitize_metadata(&err.message, MAX_ERROR_MESSAGE_CHARS),
        });
    }
    envelope
        .result
        .ok_or_else(|| SecretsBridgeError::ProtocolError {
            code: -32600,
            message: "JSON-RPC response missing result field".to_string(),
        })
}

/// Decodes a secret prompt JSON-RPC 2.0 response directly into a zeroizing
/// [`SecretPromptResponse`] without touching `serde_json` unescape scratch
/// buffers.
pub(crate) fn decode_secret_response(
    raw: Zeroizing<Vec<u8>>,
    expected_id: u64,
) -> Result<SecretPromptResponse, SecretsBridgeError> {
    let secret = decode_secret_json_rpc(raw, expected_id)?;
    Ok(SecretPromptResponse::new(SecretBytes::from_zeroizing(
        secret,
    )))
}
