//! Typed error definitions for `ourio-theme-sync`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by theme parsing, Zellij synchronization, file I/O, and pane animations.
#[derive(Debug, Error)]
pub enum ThemeSyncError {
    /// A hex color literal could not be parsed into an [`crate::palette::Rgb8`] value.
    #[error("invalid hex color `{input}`")]
    InvalidHexColor {
        /// The rejected color string.
        input: String,
    },

    /// A theme identifier contained empty or unsafe characters.
    #[error("invalid theme name `{name}`")]
    InvalidThemeName {
        /// The rejected theme name.
        name: String,
    },

    /// An imported `OuroTheme` document or Zellij KDL document was malformed.
    #[error("invalid {format} theme document: {message}")]
    InvalidTokenFormat {
        /// The source format (`json`, `toml`, or `kdl`).
        format: &'static str,
        /// Parser or schema diagnostic message.
        message: String,
    },

    /// A required token or palette reference could not be resolved.
    #[error("missing or unresolved theme token `{token}`")]
    MissingToken {
        /// Name of the missing token or unresolved reference.
        token: String,
    },

    /// Atomic file writing refused a symlink target or symlinked parent directory.
    #[error("refusing to write through symlink path `{path}`")]
    SymlinkTargetRejected {
        /// The rejected symlink path.
        path: PathBuf,
    },

    /// Filesystem I/O failure while reading or atomically writing a theme file.
    #[error("I/O error at `{path}`: {source}")]
    Io {
        /// Path associated with the I/O operation.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// Live Zellij theme synchronization failed to notify a running session.
    #[error("failed to dispatch live theme update{}: {message}", session.as_deref().map(|s| format!(" for session `{s}`")).unwrap_or_default())]
    DispatchFailed {
        /// Optional Zellij session name that failed.
        session: Option<String>,
        /// Failure description from the dispatcher.
        message: String,
    },

    /// An animation engine configuration violated required bounds.
    #[error("invalid animation configuration: {message}")]
    InvalidAnimationConfig {
        /// Description of the violated constraint.
        message: String,
    },

    /// Starting a new pane transition would exceed the configured active-transition cap.
    #[error("active pane transition capacity ({max_active}) exceeded")]
    TransitionCapacityExceeded {
        /// Configured maximum number of concurrent active transitions.
        max_active: usize,
    },
}
