//! Typed errors for the Ourio secrets bridge (`org.ouro.SecretsBridge1`).
//!
//! No error variant ever stores or formats raw secret bytes or sensitive user
//! content.

use thiserror::Error;

use crate::protocol::{Capability, PaneId};

/// Errors returned by [`crate::SecretsBridge`] and its supporting components.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SecretsBridgeError {
    /// The OuroWarden IPC bridge is disabled (`ourowarden.ipc_enabled = false`).
    #[error("secrets bridge is disabled by configuration")]
    Disabled,

    /// The bridge configuration contains an invalid timeout, TTL, or limit.
    #[error("invalid secrets bridge configuration: {reason}")]
    InvalidConfig {
        /// Static description of the configuration error.
        reason: &'static str,
    },

    /// No secrets provider is reachable on the configured transport.
    #[error("secrets provider unavailable: {reason}")]
    ProviderUnavailable {
        /// Sanitized operational reason (for example, socket not found).
        reason: String,
    },

    /// The target Unix domain socket failed ownership, permission, symlink, or
    /// peer-credential verification.
    #[error("insecure secrets bridge unix socket: {reason}")]
    InsecureSocket {
        /// Static description of the socket security check that failed.
        reason: &'static str,
    },

    /// The connected provider does not advertise a required capability.
    #[error("provider does not support required capability: {capability:?}")]
    UnsupportedCapability {
        /// Missing capability.
        capability: Capability,
    },

    /// The provider reported an incompatible interface name or protocol version.
    #[error("protocol mismatch: expected {expected}, got {actual}")]
    ProtocolMismatch {
        /// Expected interface/version descriptor.
        expected: String,
        /// Sanitized, bounded actual interface/version descriptor reported by
        /// the provider.
        actual: String,
    },

    /// The provider returned a JSON-RPC or framing protocol error.
    #[error("provider protocol error ({code}): {message}")]
    ProtocolError {
        /// JSON-RPC error code.
        code: i32,
        /// Bounded, sanitized error description.
        message: String,
    },

    /// Underlying transport I/O failed.
    #[error("secrets bridge transport I/O error: {message}")]
    TransportIo {
        /// Sanitized I/O error summary.
        message: String,
    },

    /// A request nonce failed validation.
    #[error("invalid request nonce: {reason}")]
    InvalidNonce {
        /// Reason the nonce was rejected.
        reason: &'static str,
    },

    /// Auto-fill or secret prompt was invoked without an explicit approval token.
    #[error("secret operation requires explicit user confirmation")]
    UnconfirmedRequest,

    /// The user explicitly denied the confirmation prompt.
    #[error("user denied secret confirmation")]
    ApprovalDenied,

    /// The approval token's nonce does not match the active request nonce.
    #[error("approval token nonce does not match request nonce")]
    ApprovalNonceMismatch,

    /// The approval token's prompt label or item hint does not match the
    /// active secret request.
    #[error("approval token scope does not match request")]
    ApprovalScopeMismatch,

    /// The approval token or focused pane does not match the target pane.
    #[error("approval target pane mismatch: expected {expected}, got {actual:?}")]
    ApprovalPaneMismatch {
        /// Target pane requested for auto-fill.
        expected: PaneId,
        /// Actual pane bound to the approval or currently focused.
        actual: Option<PaneId>,
    },

    /// The approval token has expired.
    #[error("approval token has expired")]
    ApprovalExpired,

    /// The approval token's expiry exceeds the configured approval TTL.
    #[error("approval token lifetime exceeds configured approval TTL")]
    ApprovalTtlExceeded,

    /// The approval token nonce has already been consumed.
    #[error("approval token nonce has already been used")]
    ApprovalAlreadyUsed,

    /// The replay-protection cache is full of unexpired nonces.
    #[error("approval nonce replay cache is at capacity")]
    NonceCacheFull,

    /// The provider returned an empty secret payload.
    #[error("secret payload is empty")]
    PayloadEmpty,

    /// The secret payload exceeded the configured byte limit.
    #[error("secret payload too large ({len} bytes exceeds limit of {max} bytes)")]
    PayloadTooLarge {
        /// Observed payload length in bytes.
        len: usize,
        /// Maximum allowed payload length in bytes.
        max: usize,
    },

    /// The secret payload is not valid UTF-8 and cannot be safely sanitized.
    #[error("secret payload is not valid UTF-8")]
    InvalidUtf8Payload,

    /// The secret payload contained a disallowed terminal control character.
    #[error("secret payload contains disallowed control character at byte offset {offset}")]
    DisallowedControlCharacter {
        /// Byte offset where the disallowed control character was detected.
        offset: usize,
    },

    /// Writing the sanitized secret bytes into the target PTY sink failed.
    #[error("failed to write secret payload to PTY sink: {message}")]
    PtyWriteFailed {
        /// Sanitized sink failure reason.
        message: String,
    },
}
