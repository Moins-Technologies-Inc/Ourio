//! Typed error definitions for `ourio-automation`.

use thiserror::Error;

/// Errors returned by the automation server and backend operations.
#[derive(Debug, Error)]
pub enum AutomationError {
    /// Automation socket is disabled in configuration (default fail-closed behavior).
    #[error("automation socket is disabled")]
    Disabled,

    /// `XDG_RUNTIME_DIR` was not provided in configuration or environment.
    #[error("XDG_RUNTIME_DIR is not set or empty")]
    MissingRuntimeDir,

    /// The configured or discovered runtime directory failed path or permission validation.
    #[error("invalid runtime directory: {0}")]
    InvalidRuntimeDir(String),

    /// Automation configuration values are out of allowed bounds.
    #[error("invalid automation configuration: {0}")]
    InvalidConfig(String),

    /// Operating system I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Cryptographic random number generation failed.
    #[error("failed to generate cryptographic token: {0}")]
    Entropy(String),

    /// Connecting peer UID did not match the server's effective UID.
    #[error("peer UID {actual} does not match expected UID {expected}")]
    PeerUidMismatch {
        /// Expected effective UID of the server process.
        expected: u32,
        /// Actual peer UID reported by the kernel via `SO_PEERCRED`.
        actual: u32,
    },

    /// Requested window, workspace, session, tab, or pane was not found.
    #[error("resource not found: {0}")]
    NotFound(String),

    /// Backend operation failed.
    #[error("backend error: {0}")]
    Backend(String),
}
