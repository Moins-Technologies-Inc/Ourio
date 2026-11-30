//! Error and diagnostic types for `ourio-settings-adapter`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Severity level of a validation diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiagnosticSeverity {
    /// Non-blocking informational or security notice (for example elevated trust flags).
    SecurityNotice,
    /// Non-blocking warning about redundant or overridden configuration.
    Warning,
    /// Blocking validation error that rejects the configuration.
    Error,
}

/// Structured validation diagnostic associated with a specific setting key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationDiagnostic {
    /// Stable machine-readable diagnostic code.
    pub code: String,
    /// Canonical setting key path (for example `terminal.ourio.automation.allow_control`).
    pub key: String,
    /// Severity level of the diagnostic.
    pub severity: DiagnosticSeverity,
    /// Human-readable explanation of the issue.
    pub message: String,
}

impl ValidationDiagnostic {
    /// Creates a new blocking error diagnostic.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{DiagnosticSeverity, ValidationDiagnostic};
    ///
    /// let diag = ValidationDiagnostic::error("code", "terminal.ourio.stack.shell", "invalid");
    /// assert_eq!(diag.severity, DiagnosticSeverity::Error);
    /// ```
    #[must_use]
    pub fn error(
        code: impl Into<String>,
        key: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            key: key.into(),
            severity: DiagnosticSeverity::Error,
            message: message.into(),
        }
    }

    /// Creates a new non-blocking warning diagnostic.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{DiagnosticSeverity, ValidationDiagnostic};
    ///
    /// let diag = ValidationDiagnostic::warning("code", "terminal.ourio.ui.animations", "overridden");
    /// assert_eq!(diag.severity, DiagnosticSeverity::Warning);
    /// ```
    #[must_use]
    pub fn warning(
        code: impl Into<String>,
        key: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            key: key.into(),
            severity: DiagnosticSeverity::Warning,
            message: message.into(),
        }
    }

    /// Creates a new elevated security notice diagnostic.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{DiagnosticSeverity, ValidationDiagnostic};
    ///
    /// let diag = ValidationDiagnostic::security_notice(
    ///     "code",
    ///     "terminal.ourio.automation.enabled",
    ///     "elevated",
    /// );
    /// assert_eq!(diag.severity, DiagnosticSeverity::SecurityNotice);
    /// ```
    #[must_use]
    pub fn security_notice(
        code: impl Into<String>,
        key: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            key: key.into(),
            severity: DiagnosticSeverity::SecurityNotice,
            message: message.into(),
        }
    }
}

/// Errors returned by settings parsing, validation, explanation, and preview operations.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// Failed to parse TOML into the strict typed settings schema.
    #[error("failed to parse settings TOML: {0}")]
    Parse(#[from] toml::de::Error),

    /// One or more validation rules failed.
    #[error("settings validation failed with {} diagnostic(s)", .0.len())]
    Validation(Vec<ValidationDiagnostic>),

    /// Requested setting key does not exist in the schema.
    #[error("unknown setting key: {0}")]
    UnknownKey(String),

    /// Failed to render settings to TOML.
    #[error("failed to render settings TOML: {0}")]
    Render(#[from] toml::ser::Error),
}
