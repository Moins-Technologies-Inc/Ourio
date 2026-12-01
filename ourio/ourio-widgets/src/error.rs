//! Typed error definitions for `ourio-widgets`.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{BackendKind, WidgetKind};

/// Severity classification for widget configuration diagnostics.
///
/// # Examples
///
/// ```
/// use ourio_widgets::DiagnosticSeverity;
///
/// assert_ne!(DiagnosticSeverity::Warning, DiagnosticSeverity::Error);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiagnosticSeverity {
    /// Non-blocking warning or security notice.
    Warning,
    /// Blocking validation failure.
    Error,
}

/// Structured diagnostic produced by widget configuration validation.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{ConfigDiagnostic, DiagnosticSeverity};
///
/// let diag = ConfigDiagnostic {
///     code: "invalid_widget_id".to_owned(),
///     key: "terminal.ourio.widgets.layout".to_owned(),
///     severity: DiagnosticSeverity::Error,
///     message: "widget identifier is invalid".to_owned(),
/// };
/// assert_eq!(diag.severity, DiagnosticSeverity::Error);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigDiagnostic {
    /// Stable machine-readable diagnostic code.
    pub code: String,
    /// Canonical setting key path (`terminal.ourio.widgets.*`).
    pub key: String,
    /// Severity level.
    pub severity: DiagnosticSeverity,
    /// Human-readable description without secrets or user content.
    pub message: String,
}

/// Reason an external fallback command was rejected before execution.
///
/// # Examples
///
/// ```
/// use ourio_widgets::CommandRejectReason;
///
/// let reason = CommandRejectReason::ShellWrapper;
/// assert_eq!(reason, CommandRejectReason::ShellWrapper);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRejectReason {
    /// Program name or path was empty.
    EmptyProgram,
    /// Program is a forbidden shell or script interpreter wrapper.
    ShellWrapper,
    /// Program used a relative path containing a path separator.
    RelativePath,
    /// Program path contained a parent-directory traversal component (`..`).
    PathTraversal,
    /// Program contained an ASCII control character or NUL byte.
    ControlCharacter,
    /// Program was not present in the configured allowlist.
    NotAllowlisted,
    /// An argument contained an ASCII control character or NUL byte.
    ArgControlCharacter,
    /// A widget action operand failed strict syntax or flag-injection validation.
    InvalidOperand,
}

/// Typed parsing failure category for fallback command output.
///
/// # Examples
///
/// ```
/// use ourio_widgets::ParseErrorKind;
///
/// let kind = ParseErrorKind::InvalidNumber;
/// assert_eq!(kind, ParseErrorKind::InvalidNumber);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorKind {
    /// Output was empty when structured fields were required.
    EmptyOutput,
    /// Expected numeric value could not be parsed.
    InvalidNumber,
    /// Expected delimiter or field layout was missing.
    MalformedFormat,
}

/// Typed errors returned by widget policy, command runner, and backend operations.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetError, WidgetKind};
///
/// let err = WidgetError::UnlockRequired {
///     widget: WidgetKind::Bluetooth,
///     action: "bluetooth.pair",
/// };
/// assert!(err.to_string().contains("unlock required"));
/// ```
#[derive(Debug, Error)]
pub enum WidgetError {
    /// Action requires an unlocked desktop session.
    #[error("unlock required for widget {widget:?} action '{action}'")]
    UnlockRequired {
        /// Target widget kind.
        widget: WidgetKind,
        /// Static action identifier.
        action: &'static str,
    },

    /// Requested backend is unavailable.
    #[error("widget backend {backend:?} is unavailable")]
    BackendUnavailable {
        /// Backend that could not be reached.
        backend: BackendKind,
    },

    /// Fallback command was rejected by the allowlist or input validator.
    #[error("command rejected: {reason:?}")]
    CommandRejected {
        /// Specific validation rule that failed.
        reason: CommandRejectReason,
    },

    /// Fallback command exceeded its monotonic execution timeout and was killed.
    #[error("command '{program}' timed out after {timeout:?}")]
    CommandTimedOut {
        /// Program name or path.
        program: String,
        /// Configured timeout duration.
        timeout: Duration,
    },

    /// Fallback command exited with a non-zero status or signal.
    #[error("command '{program}' failed with exit code {exit_code:?}")]
    CommandFailed {
        /// Program name or path.
        program: String,
        /// Process exit code, if terminated normally.
        exit_code: Option<i32>,
    },

    /// Fallback command exceeded the configured stdout/stderr byte cap.
    #[error("command '{program}' exceeded output limit of {max_bytes} bytes")]
    OutputTooLarge {
        /// Program name or path.
        program: String,
        /// Configured maximum byte cap.
        max_bytes: usize,
    },

    /// I/O error while spawning or reading a fallback command.
    #[error("I/O error executing '{program}': {source}")]
    Io {
        /// Program name or path.
        program: String,
        /// Underlying OS I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Fallback command output could not be parsed.
    #[error("failed to parse {widget:?} output: {detail:?}")]
    ParseError {
        /// Widget whose output failed to parse.
        widget: WidgetKind,
        /// Specific parse failure category.
        detail: ParseErrorKind,
    },

    /// JSON serialization or deserialization failed.
    #[error("widget JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Action is not supported by the active backend.
    #[error("unsupported action '{action}' for widget {widget:?}")]
    UnsupportedAction {
        /// Target widget kind.
        widget: WidgetKind,
        /// Static action identifier.
        action: &'static str,
    },

    /// Widget TOML configuration failed to parse.
    #[error("failed to parse widget configuration: {message}")]
    ConfigParse {
        /// Sanitized TOML parser error message.
        message: String,
    },

    /// Widget TOML configuration failed to render.
    #[error("failed to render widget configuration: {message}")]
    ConfigRender {
        /// TOML serialization error message.
        message: String,
    },

    /// Widget configuration violated one or more validation rules.
    #[error("widget configuration validation failed ({} error(s))", .0.len())]
    ConfigValidation(Vec<ConfigDiagnostic>),

    /// Requested setting key is not registered in the widget schema.
    #[error("unknown widget setting key '{key}'")]
    UnknownSettingKey {
        /// Setting key path that was queried.
        key: String,
    },
}
