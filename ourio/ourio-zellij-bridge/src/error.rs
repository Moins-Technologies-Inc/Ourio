//! Typed error definitions for the Phase 1 Zellij bridge.

use std::path::PathBuf;

/// Errors returned by protocol parsing, state synchronization, CLI execution,
/// and disconnect recovery in `ourio-zellij-bridge`.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::BridgeError;
///
/// let err = BridgeError::InvalidTabIndex { index: 0 };
/// assert!(err.to_string().contains("0"));
/// ```
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// Incoming event or outgoing pipe payload exceeded its maximum byte budget.
    #[error("bridge payload too large: {size} bytes exceeds max {max} bytes")]
    PayloadTooLarge {
        /// Actual byte length of the payload.
        size: usize,
        /// Configured maximum byte length.
        max: usize,
    },

    /// Event envelope declared an unsupported schema version.
    #[error("unsupported bridge schema `{found}`; expected `{expected}`")]
    InvalidSchema {
        /// Expected schema identifier.
        expected: &'static str,
        /// Schema identifier found in the incoming payload.
        found: String,
    },

    /// JSON event payload could not be decoded into a valid bridge envelope.
    #[error("failed to parse bridge protocol payload: {message}")]
    ProtocolParse {
        /// Sanitized parser diagnostic message.
        message: String,
    },

    /// Zellij session name failed strict safety validation.
    #[error("invalid Zellij session name: {reason}")]
    InvalidSessionName {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Zellij tab name failed strict safety validation.
    #[error("invalid Zellij tab name: {reason}")]
    InvalidTabName {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Zellij pane name failed strict safety validation.
    #[error("invalid Zellij pane name: {reason}")]
    InvalidPaneName {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Zellij pane identifier failed validation (`<digits>`, `terminal_<digits>`, or `plugin_<digits>`).
    #[error("invalid Zellij pane id: {reason}")]
    InvalidPaneId {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// 1-based Zellij tab index was invalid (for example `0`).
    #[error("invalid 1-based Zellij tab index: {index}")]
    InvalidTabIndex {
        /// Rejected tab index.
        index: usize,
    },

    /// Zellij binary path or name failed validation.
    #[error("invalid zellij binary: {reason}")]
    InvalidBinary {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Filesystem path (socket dir or working directory) failed strict validation.
    #[error("invalid path: {reason}")]
    InvalidPath {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Outgoing pipe operation name or payload failed validation.
    #[error("invalid bridge pipe payload: {reason}")]
    InvalidPipePayload {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Spawning the `zellij` child process failed.
    #[error("failed to spawn zellij binary `{binary}`: {source}")]
    SpawnFailed {
        /// Validated binary path that failed to spawn.
        binary: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// Child `zellij` invocation exceeded its configured timeout and was killed.
    #[error("zellij command timed out after {timeout_ms} ms")]
    CommandTimedOut {
        /// Configured timeout in milliseconds.
        timeout_ms: u64,
    },

    /// Child `zellij` invocation exited with a non-zero status.
    #[error("zellij command failed (exit_code={exit_code:?}): {stderr}")]
    CommandFailed {
        /// Process exit code, or `None` if terminated by signal.
        exit_code: Option<i32>,
        /// Bounded, sanitized stderr summary.
        stderr: String,
    },

    /// Target Zellij session disconnected or exited unexpectedly.
    #[error("zellij session `{session}` disconnected: {reason}")]
    SessionDisconnected {
        /// Name of the disconnected session.
        session: String,
        /// Diagnostic reason for the disconnect.
        reason: String,
    },

    /// Underlying I/O error while managing child pipes or process wait state.
    #[error("bridge I/O error: {source}")]
    Io {
        /// Underlying OS I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Synchronized bridge state reached its maximum tracked capacity for a resource.
    #[error("bridge state capacity exceeded for {resource}: max {max}")]
    CapacityExceeded {
        /// Bounded resource category (`sessions`, `tabs`, or `panes`).
        resource: &'static str,
        /// Configured maximum capacity.
        max: usize,
    },
}
