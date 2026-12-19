//! Typed error definitions for [`crate`] operations.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by `ourio-hermes` command building, breadcrumb resolution,
/// serialization policy validation, and Zellij resurrection registration.
///
/// The text of an error may carry a path or what another program printed.
/// A caller that logs must map the variant to a word of its own and drop
/// the text.
///
/// # Examples
///
/// ```
/// use ourio_hermes::{HermesRecoveryError, ProfileName};
///
/// let refused = ProfileName::new("Not A Profile").expect_err("refused");
/// assert!(matches!(refused, HermesRecoveryError::InvalidProfileName { .. }));
/// assert!(refused.to_string().starts_with("invalid Hermes profile name"));
/// ```
#[derive(Debug, Error)]
pub enum HermesRecoveryError {
    /// The configured binary name or path is invalid or unsafe.
    #[error("invalid binary path: {reason}")]
    InvalidBinary {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A Hermes session identifier failed strict format validation.
    #[error("invalid Hermes session id: {reason}")]
    InvalidSessionId {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A working directory path failed absolute, traversal, or metacharacter checks.
    #[error("invalid working directory: {reason}")]
    InvalidCwd {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// The configured `$HERMES_HOME` directory path is invalid (relative or contains `.`/`..`).
    #[error("invalid HERMES_HOME path: {reason}")]
    InvalidHermesHome {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A Zellij pane identifier failed validation.
    #[error("invalid Zellij pane id: {reason}")]
    InvalidPaneId {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A Zellij session name failed validation.
    #[error("invalid Zellij session name: {reason}")]
    InvalidSessionName {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A terminal device name cannot be turned into a breadcrumb key.
    #[error("invalid terminal device: {reason}")]
    InvalidTtyDevice {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A Hermes profile name failed validation.
    #[error("invalid Hermes profile name: {reason}")]
    InvalidProfileName {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A serialization policy parameter was out of range.
    #[error("invalid serialization policy: {reason}")]
    InvalidPolicy {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A serialization policy attempted to enable pane viewport serialization
    /// for an alt-screen or Hermes Agent pane.
    #[error("viewport serialization hygiene violation for {workload} pane")]
    ViewportHygieneViolation {
        /// Workload classification that requires `serialize_pane_viewport false`.
        workload: &'static str,
    },

    /// A recovery action was invalid or incompatible with the requested operation.
    #[error("invalid recovery action: {reason}")]
    InvalidAction {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// An argv vector passed to Zellij resurrection registration failed validation.
    #[error("invalid resurrection argv: {reason}")]
    InvalidArgv {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A breadcrumb file or one of its ancestor directories is a symbolic link.
    #[error("refusing symbolic link at {}", path.display())]
    SymlinkRejected {
        /// Path where the symbolic link was detected.
        path: PathBuf,
    },

    /// A breadcrumb file exceeded the maximum permitted byte size.
    #[error("breadcrumb {} exceeds maximum size of {max_bytes} bytes", path.display())]
    BreadcrumbTooLarge {
        /// Path to the oversized breadcrumb file.
        path: PathBuf,
        /// Configured byte ceiling.
        max_bytes: u64,
    },

    /// A breadcrumb target is not a regular file (for example a FIFO or directory).
    #[error("breadcrumb {} is not a regular file", path.display())]
    BreadcrumbNotRegularFile {
        /// Path to the non-regular file.
        path: PathBuf,
    },

    /// A breadcrumb file could not be parsed or contained invalid fields.
    #[error("malformed breadcrumb {}: {reason}", path.display())]
    BreadcrumbMalformed {
        /// Path to the malformed breadcrumb file.
        path: PathBuf,
        /// Parse or schema failure detail.
        reason: String,
    },

    /// A breadcrumb file is older than the configured staleness threshold.
    #[error(
        "breadcrumb {} is stale ({age_secs}s old; max {max_age_secs}s)",
        path.display()
    )]
    BreadcrumbStale {
        /// Path to the stale breadcrumb file.
        path: PathBuf,
        /// Observed age in seconds.
        age_secs: u64,
        /// Maximum permitted age in seconds.
        max_age_secs: u64,
    },

    /// Underlying filesystem I/O failure.
    #[error("I/O error{}: {source}", path.as_ref().map(|p| format!(" at {}", p.display())).unwrap_or_default())]
    Io {
        /// Optional path associated with the I/O error.
        path: Option<PathBuf>,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// Spawning the `zellij` binary failed.
    #[error("failed to spawn zellij binary {}: {source}", binary.display())]
    RegistrarSpawnFailed {
        /// Path to the Zellij binary that failed to spawn.
        binary: PathBuf,
        /// Underlying spawn error.
        #[source]
        source: std::io::Error,
    },

    /// The `zellij action set-resurrect-command` process exceeded its timeout.
    #[error("zellij set-resurrect-command timed out after {timeout_ms}ms")]
    RegistrarTimedOut {
        /// Configured timeout in milliseconds.
        timeout_ms: u64,
    },

    /// The `zellij` process exited with a non-zero status.
    #[error("zellij set-resurrect-command failed (exit {exit_code:?}): {stderr}")]
    RegistrarFailed {
        /// Process exit code, or `None` if terminated by signal.
        exit_code: Option<i32>,
        /// Captured stderr output (bounded).
        stderr: String,
    },
}
