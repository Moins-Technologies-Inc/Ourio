//! Typed error enum for `ourio-history-search`.

use std::io;

use thiserror::Error;

/// Errors returned by [`crate::HistorySearchEngine`] and its backing readers.
///
/// Error messages never embed raw command text, scrollback text, transcript
/// content, or user search queries.
#[derive(Debug, Error)]
pub enum HistorySearchError {
    /// Querying [`crate::HistorySource::HermesTranscripts`] was attempted while
    /// `allow_hermes_transcripts` is `false`.
    #[error("Hermes transcript search is disabled; opt in via HistorySearchConfig")]
    HermesTranscriptsDisabled,

    /// Hermes transcript search was enabled, but no database path was configured.
    #[error("Hermes transcript database path is not configured")]
    MissingHermesDbPath,

    /// A database or sidecar path failed absolute/non-symlink/non-traversal
    /// safety validation.
    #[error("unsafe database path: {reason}")]
    UnsafePath {
        /// Static safety violation description.
        reason: &'static str,
    },

    /// The configured Hermes transcript SQLite database is missing the required
    /// `messages` table.
    #[error("Hermes transcript database is missing required 'messages' table")]
    InvalidHermesSchema,

    /// An underlying Atuin reader error occurred.
    #[error("Atuin history reader error: {0}")]
    Atuin(#[from] ourio_atuin::AtuinError),

    /// An underlying session-map correlation store error occurred.
    #[error("session map store error: {0}")]
    SessionMap(#[from] ourio_session_map::SessionMapError),

    /// A read-only SQLite operation failed.
    #[error("SQLite query failed: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// A filesystem metadata or descriptor check failed.
    #[error("filesystem operation '{operation}' failed: {source}")]
    Io {
        /// Static operation identifier.
        operation: &'static str,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
}
