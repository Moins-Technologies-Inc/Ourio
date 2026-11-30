//! Typed error definitions for `ourio-atuin`.

use std::path::PathBuf;

use thiserror::Error;

use crate::schema::SchemaReport;

/// Errors returned by `ourio-atuin` operations.
#[derive(Debug, Error)]
pub enum AtuinError {
    /// The target Atuin SQLite database does not match the embedded
    /// `atuin-client` schema; the adapter failed closed to avoid mutating or
    /// misreading the database.
    #[error("atuin history database schema skew detected: {0:?}")]
    SchemaSkew(Box<SchemaReport>),

    /// Local-only privacy validation rejected the supplied configuration.
    #[error("local-only privacy violation: {reason}")]
    PrivacyViolation {
        /// Human-readable description of the violated invariant.
        reason: &'static str,
    },

    /// Parsing a TOML configuration failed.
    #[error("invalid TOML configuration: {0}")]
    TomlParse(#[from] toml::de::Error),

    /// `atuin-client` rejected the generated or supplied configuration.
    #[error("atuin-client rejected configuration: {0}")]
    AtuinConfigValidation(String),

    /// Sidecar session map JSON serialization or deserialization failed.
    #[error("sidecar session map serialization error: {0}")]
    SessionMapSerde(#[from] serde_json::Error),

    /// Sidecar session map carries an unsupported future schema version.
    #[error("unsupported sidecar session map schema version {found} (supported: {supported})")]
    UnsupportedSidecarVersion {
        /// Schema version found on disk.
        found: u32,
        /// Schema version supported by this build.
        supported: u32,
    },

    /// A required identifier (such as `ATUIN_SESSION` or a pane coordinate field)
    /// was empty or invalid.
    #[error("invalid identifier for {field}")]
    InvalidIdentifier {
        /// Name of the invalid field.
        field: &'static str,
    },

    /// A filesystem path failed symlink, parent-traversal, or file-type safety checks.
    #[error("unsafe filesystem path at {path}: {reason}")]
    UnsafePath {
        /// Rejected path.
        path: PathBuf,
        /// Reason the path was refused.
        reason: &'static str,
    },

    /// Underlying read-only SQLite operation failed.
    #[error("sqlite read error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Embedded `atuin-client` database operation failed.
    #[error("embedded atuin-client error: {0}")]
    EmbeddedClient(String),

    /// Subprocess CLI fallback (`atuin search --format`) failed, timed out, or
    /// exceeded its output budget.
    #[error("atuin CLI fallback error: {reason}")]
    CliFallback {
        /// Structured, command-redacted failure description.
        reason: String,
    },

    /// Filesystem I/O failed at a specific path.
    #[error("filesystem error at {path}: {source}")]
    Io {
        /// Path involved in the I/O failure.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
}
