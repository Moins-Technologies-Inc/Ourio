//! Typed error definitions for `ourio-session-tools`.

use thiserror::Error;

/// Which bounded recording limit was exceeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingLimitKind {
    /// Maximum number of recorded events exceeded.
    MaxEvents,
    /// Maximum total payload bytes exceeded.
    MaxBytes,
    /// Single event payload exceeded the per-event byte cap.
    MaxEventBytes,
}

/// Errors returned by source navigation, terminal recording/replay, and scrollback export.
#[derive(Debug, Error)]
pub enum SessionToolError {
    /// Source span syntax or characters are invalid.
    #[error("invalid source span: {reason}")]
    InvalidSourceSpan {
        /// Short static reason describing the rejection.
        reason: &'static str,
    },
    /// Current working directory from OSC 7 failed validation.
    #[error("invalid working directory: {reason}")]
    InvalidCwd {
        /// Short static reason describing the rejection.
        reason: &'static str,
    },
    /// Allowed root directory is invalid or cannot be canonicalized.
    #[error("invalid allowed root directory: {reason}")]
    InvalidAllowedRoot {
        /// Short static reason describing the rejection.
        reason: &'static str,
    },
    /// Resolved target path escapes the allowed root directory.
    #[error("resolved path escapes allowed root")]
    PathOutsideAllowedRoot,
    /// Target file does not exist or is not a regular file.
    #[error("source target not found")]
    PathNotFound,
    /// Editor binary path is invalid, missing, or not executable.
    #[error("invalid editor binary: {reason}")]
    InvalidEditorBinary {
        /// Short static reason describing the rejection.
        reason: &'static str,
    },
    /// Editor binary resolved to a forbidden shell or script interpreter wrapper.
    #[error("forbidden shell or interpreter wrapper: {name}")]
    ShellWrapperForbidden {
        /// Basename of the rejected wrapper binary.
        name: String,
    },
    /// Custom editor template arguments are invalid.
    #[error("invalid editor template: {reason}")]
    EditorTemplateInvalid {
        /// Short static reason describing the rejection.
        reason: &'static str,
    },
    /// Recording was attempted while opt-in recording is disabled.
    #[error("terminal recording is disabled by configuration")]
    RecordingDisabled,
    /// Recording operation requires an active recording session.
    #[error("no active terminal recording session")]
    RecordingNotActive,
    /// Attempted to start a recording while one is already active.
    #[error("a terminal recording session is already active")]
    RecordingAlreadyActive,
    /// Terminal dimensions for recording are invalid (zero cols or rows).
    #[error("invalid terminal dimensions: cols and rows must be non-zero")]
    InvalidDimensions,
    /// Recording exceeded a configured memory or count bound.
    #[error("recording limit exceeded: {kind:?}")]
    RecordingLimitExceeded {
        /// Specific bound that was exceeded.
        kind: RecordingLimitKind,
    },
    /// Event timestamp moved backwards relative to the previous event.
    #[error("non-monotonic timestamp: {provided_us}us < {previous_us}us")]
    NonMonotonicTimestamp {
        /// Previous recorded timestamp in microseconds.
        previous_us: u64,
        /// Rejected timestamp in microseconds.
        provided_us: u64,
    },
    /// Deserializing a JSON-lines recording failed validation.
    #[error("invalid recording format at line {line}: {reason}")]
    InvalidRecordingFormat {
        /// 1-based line number where parsing failed.
        line: usize,
        /// Short static reason describing the format error.
        reason: &'static str,
    },
    /// Recording format version is unsupported.
    #[error("unsupported recording format version: {version}")]
    UnsupportedRecordingVersion {
        /// Version number found in the header.
        version: u32,
    },
    /// Replay speed multiplier is non-finite or outside allowed bounds.
    #[error("invalid replay speed multiplier")]
    InvalidReplaySpeed,
    /// Export detected potential secrets and requires explicit user confirmation.
    #[error(
        "secret redaction confirmation required ({findings_count} potential findings)"
    )]
    SecretConfirmationRequired {
        /// Count of detected secret spans (values are never included).
        findings_count: usize,
    },
    /// Underlying filesystem I/O error.
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
}
