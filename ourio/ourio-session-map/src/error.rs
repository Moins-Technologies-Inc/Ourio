//! Typed errors for the Ourio sidecar session correlation store.

use thiserror::Error;

/// Errors returned by [`crate::SessionMapStore`] and path resolution helpers.
///
/// # Examples
///
/// ```rust
/// use ourio_session_map::{SessionMapError, resolve_db_path};
/// use std::ffi::OsStr;
///
/// let err = resolve_db_path(Some(OsStr::new("relative/state")), None).unwrap_err();
/// assert!(matches!(err, SessionMapError::UnsafePath { .. }));
/// ```
#[derive(Debug, Error)]
pub enum SessionMapError {
    /// A filesystem path failed security validation (relative, traversal, NUL,
    /// symlink, or non-regular file).
    #[error("unsafe database path: {reason}")]
    UnsafePath {
        /// Human-readable reason the path was rejected.
        reason: &'static str,
    },

    /// Neither `XDG_STATE_HOME` nor `HOME` was set to resolve the default DB path.
    #[error("cannot resolve default state directory: neither XDG_STATE_HOME nor HOME is set")]
    MissingStateDirectory,

    /// An `ATUIN_SESSION` value was not a valid UUID string.
    #[error("invalid ATUIN_SESSION UUID format: {reason}")]
    InvalidUuid {
        /// Reason the UUID string failed validation.
        reason: &'static str,
    },

    /// A metadata identifier failed validation (empty, too long, or control chars).
    #[error("invalid identifier for field '{field}': {reason}")]
    InvalidIdentifier {
        /// Name of the invalid metadata field.
        field: &'static str,
        /// Reason validation failed.
        reason: &'static str,
    },

    /// A binding timestamp was negative or out of order.
    #[error("invalid timestamp: {reason}")]
    InvalidTimestamp {
        /// Reason the timestamp failed validation.
        reason: &'static str,
    },

    /// A resurrection predecessor did not match any existing binding.
    #[error("resurrection predecessor matched no existing session binding")]
    PredecessorNotFound,

    /// A resurrection link would create a self-reference or ancestor cycle.
    #[error("resurrection cycle detected: {reason}")]
    ResurrectionCycle {
        /// Human-readable reason the resurrection link was rejected.
        reason: &'static str,
    },

    /// The SQLite database did not activate WAL journal mode as required.
    #[error("expected SQLite WAL journal mode, got '{actual}'")]
    WalModeUnavailable {
        /// Actual journal mode reported by SQLite.
        actual: String,
    },

    /// The on-disk schema version is unsupported by this crate.
    #[error("unsupported session-map schema version {found} (supported: {supported})")]
    UnsupportedSchemaVersion {
        /// Version found in `schema_meta`.
        found: u32,
        /// Version supported by this library.
        supported: u32,
    },

    /// Underlying filesystem I/O error.
    #[error("filesystem I/O error during {operation}: {source}")]
    Io {
        /// Short label for the failing filesystem operation.
        operation: &'static str,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// Underlying SQLite error.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}
