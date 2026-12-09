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

    /// The settings directory or file is a symlink or not a regular file
    /// (E601).
    #[error("refusing symlinked or non-regular Ourio settings path")]
    UnsafePath,

    /// The settings directory or file is owned by another user, or the
    /// directory is writable by its group or by everyone.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsError;
    ///
    /// let err = SettingsError::OwnerOrMode;
    /// assert_eq!(err.code(), "settings_path_owner_or_mode");
    /// assert!(err.is_unsafe_path());
    /// ```
    #[error("refusing Ourio settings path: wrong owner, or directory writable by others")]
    OwnerOrMode,

    /// The settings file is larger than the accepted limit.
    #[error("Ourio settings file exceeds size limit")]
    TooLarge,

    /// The settings file is not valid UTF-8.
    #[error("Ourio settings file is not valid UTF-8")]
    InvalidUtf8,

    /// Reading the settings file failed; only the error kind is kept.
    #[error("cannot read Ourio settings ({0:?})")]
    Io(std::io::ErrorKind),

    /// The settings file is not valid settings TOML. Only the position is
    /// kept: the parser message and the source line may echo file content.
    #[error(
        "Ourio settings file is not valid settings TOML (line {line}, column {column})"
    )]
    FileParse {
        /// One-based line of the first rejected token.
        line: usize,
        /// One-based column (in characters) of the first rejected token.
        column: usize,
    },

    /// Attempted to store a credential key (`terminal.ourio.atuin.sync_token`) in
    /// plaintext `settings.toml` (E615, hub `AGENTS.md` §8).
    #[error(
        "credentials cannot be stored in settings.toml; use Secret Service / Bitwarden"
    )]
    CredentialStorageForbidden,

    /// An edit moves an elevated security key off its safe default or introduces a
    /// new security notice and requires explicit confirmation (`--confirm-elevated`).
    #[error("elevated security confirmation required (--confirm-elevated)")]
    ElevatedConfirmationRequired {
        /// Canonical names of elevated keys moving off safe defaults.
        keys: Vec<String>,
        /// Newly introduced security notice diagnostics.
        notices: Vec<ValidationDiagnostic>,
    },

    /// A CLI or panel string value could not be parsed for the target setting's type
    /// or constraint. The reason never echoes raw user input.
    #[error("invalid value for {key}: {reason}")]
    InvalidValue {
        /// Canonical setting key path.
        key: String,
        /// Static value-free explanation of the expected syntax or range.
        reason: String,
    },
}

impl SettingsError {
    /// Stable, value-free error code for logs and notices.
    ///
    /// For [`SettingsError::Validation`] this is the code of the first
    /// blocking diagnostic.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsError;
    ///
    /// assert_eq!(SettingsError::UnsafePath.code(), "settings_path_unsafe");
    /// assert_eq!(SettingsError::TooLarge.code(), "settings_file_too_large");
    /// ```
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::Parse(_) | Self::FileParse { .. } => "settings_parse",
            Self::Validation(diagnostics) => diagnostics
                .iter()
                .find(|d| d.severity == DiagnosticSeverity::Error)
                .map_or("settings_validation", |d| d.code.as_str()),
            Self::UnknownKey(_) => "settings_unknown_key",
            Self::Render(_) => "settings_render",
            Self::UnsafePath => "settings_path_unsafe",
            Self::OwnerOrMode => "settings_path_owner_or_mode",
            Self::TooLarge => "settings_file_too_large",
            Self::InvalidUtf8 => "settings_invalid_utf8",
            Self::Io(_) => "settings_io",
            Self::CredentialStorageForbidden => "atuin_sync_token_file_forbidden",
            Self::ElevatedConfirmationRequired { .. } => {
                "settings_elevated_confirmation_required"
            }
            Self::InvalidValue { .. } => "settings_invalid_value",
        }
    }

    /// The setting key a validation error is about, for notices.
    ///
    /// Only schema keys are returned (they are fixed names, never file
    /// content); parse errors and path errors have no key.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{SettingsError, validate_toml};
    ///
    /// let err = validate_toml("[terminal.ourio.ui]\nsidebar_width_px = 9999\n")
    ///     .expect_err("out of range");
    /// assert_eq!(err.key(), Some("terminal.ourio.ui.sidebar_width_px"));
    /// assert_eq!(SettingsError::TooLarge.key(), None);
    /// ```
    #[must_use]
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Validation(diagnostics) => diagnostics
                .iter()
                .find(|d| d.severity == DiagnosticSeverity::Error)
                .map(|d| d.key.as_str())
                .filter(|key| crate::schema::descriptor_for(key).is_some()),
            Self::InvalidValue { key, .. } => {
                Some(key.as_str()).filter(|k| crate::schema::descriptor_for(k).is_some())
            }
            Self::CredentialStorageForbidden => Some("terminal.ourio.atuin.sync_token"),
            _ => None,
        }
    }

    /// Returns `true` when the settings path was refused: the symlink and
    /// regular-file checks ([`SettingsError::UnsafePath`]) or the ownership
    /// and directory-mode checks ([`SettingsError::OwnerOrMode`]). Either
    /// makes start-up fail closed.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::SettingsError;
    ///
    /// assert!(SettingsError::UnsafePath.is_unsafe_path());
    /// assert!(SettingsError::OwnerOrMode.is_unsafe_path());
    /// assert!(!SettingsError::TooLarge.is_unsafe_path());
    /// ```
    #[must_use]
    pub const fn is_unsafe_path(&self) -> bool {
        matches!(self, Self::UnsafePath | Self::OwnerOrMode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_none_for_a_key_that_is_not_in_the_schema() {
        let err = SettingsError::Validation(vec![ValidationDiagnostic::error(
            "some_code",
            "terminal.ourio.not_a.schema_key",
            "message",
        )]);
        assert_eq!(err.key(), None, "only schema keys are ever shown");
        assert_eq!(err.code(), "some_code");
    }
}
