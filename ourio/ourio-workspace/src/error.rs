//! Typed error enum and structured load diagnostics for workspace operations.

use std::path::PathBuf;

use thiserror::Error;

use crate::model::WorkspaceId;
use crate::registry::WorkspaceRegistry;

/// Errors returned by workspace validation, registry operations, and persistence.
///
/// # Examples
///
/// ```
/// use ourio_workspace::{WorkspaceError, WorkspaceId};
///
/// let err = WorkspaceId::new("bad/id").unwrap_err();
/// assert!(matches!(err, WorkspaceError::InvalidId { .. }));
/// ```
#[derive(Debug, Error)]
pub enum WorkspaceError {
    /// A workspace identifier failed validation.
    #[error("invalid workspace id '{value}': {reason}")]
    InvalidId {
        /// The rejected identifier value.
        value: String,
        /// The reason validation failed.
        reason: &'static str,
    },
    /// A workspace display name failed validation.
    #[error("invalid workspace name '{value}': {reason}")]
    InvalidName {
        /// The rejected name value.
        value: String,
        /// The reason validation failed.
        reason: &'static str,
    },
    /// A workspace metadata field failed validation.
    #[error("invalid workspace field '{field}': {reason}")]
    InvalidField {
        /// Name of the invalid field.
        field: &'static str,
        /// The reason validation failed.
        reason: &'static str,
    },
    /// A configured filesystem path failed validation.
    #[error("invalid path for '{field}': {reason}")]
    InvalidPath {
        /// Name of the path field.
        field: &'static str,
        /// The rejected path.
        path: PathBuf,
        /// The reason validation failed.
        reason: &'static str,
    },
    /// A workspace with the same identifier already exists.
    #[error("duplicate workspace id '{id}'")]
    DuplicateId {
        /// The colliding workspace identifier.
        id: WorkspaceId,
    },
    /// A workspace with the same display name already exists.
    #[error("duplicate workspace name '{name}'")]
    DuplicateName {
        /// The colliding workspace name.
        name: String,
    },
    /// No workspace matched the requested identifier.
    #[error("workspace '{id}' not found")]
    NotFound {
        /// The missing workspace identifier.
        id: WorkspaceId,
    },
    /// A requested index was outside the current registry bounds.
    #[error("workspace index {index} out of bounds for length {len}")]
    IndexOutOfBounds {
        /// The out-of-bounds index.
        index: usize,
        /// The current number of registered workspaces.
        len: usize,
    },
    /// Refused to read or write through a symbolic link.
    #[error("refused symbolic link at '{}'", path.display())]
    SymlinkRefused {
        /// The path that resolved to a symbolic link.
        path: PathBuf,
    },
    /// Neither `XDG_CONFIG_HOME` nor `HOME` was set in the environment.
    #[error("could not determine config directory from XDG_CONFIG_HOME or HOME")]
    MissingConfigDir,
    /// Config file failed to parse or validate as supported workspace TOML.
    #[error("failed to parse workspace config '{}': {message}", path.display())]
    ParseConfig {
        /// Path to the config file.
        path: PathBuf,
        /// Structured parse or schema diagnostic message.
        message: String,
        /// Optional 1-based line number where parsing failed.
        line: Option<usize>,
        /// Optional 1-based column number where parsing failed.
        column: Option<usize>,
    },
    /// Failed to serialize a workspace registry to TOML.
    #[error("failed to serialize workspace config: {message}")]
    SerializeConfig {
        /// Serialization error description.
        message: String,
    },
    /// Filesystem I/O failure.
    #[error("I/O error during {operation} on '{}': {source}", path.display())]
    Io {
        /// Short label for the I/O operation.
        operation: &'static str,
        /// Path involved in the I/O operation.
        path: PathBuf,
        /// Underlying OS I/O error.
        #[source]
        source: std::io::Error,
    },
}

/// Structured diagnostic emitted when loading a broken config triggers safe recovery.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use ourio_workspace::ConfigDiagnostic;
///
/// let diag = ConfigDiagnostic {
///     path: PathBuf::from("/tmp/workspaces.toml"),
///     summary: "failed to parse workspace config".to_owned(),
///     detail: "expected '='".to_owned(),
///     line: Some(2),
///     column: Some(5),
///     preserved_original: true,
/// };
/// assert!(diag.preserved_original);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDiagnostic {
    /// Path to the config file that failed to load.
    pub path: PathBuf,
    /// Short human-readable summary of the failure category.
    pub summary: String,
    /// Detailed error description for logs and UI notices.
    pub detail: String,
    /// Optional 1-based line number of the failure.
    pub line: Option<usize>,
    /// Optional 1-based column number of the failure.
    pub column: Option<usize>,
    /// Whether the original broken file was preserved untouched on disk.
    pub preserved_original: bool,
}

impl ConfigDiagnostic {
    /// Builds a structured diagnostic from a [`WorkspaceError`] and config path.
    pub(crate) fn from_error(path: PathBuf, err: &WorkspaceError) -> Self {
        let (summary, line, column) = match err {
            WorkspaceError::ParseConfig { line, column, .. } => {
                ("invalid workspace TOML config".to_owned(), *line, *column)
            }
            WorkspaceError::DuplicateId { .. } => {
                ("duplicate workspace id in config".to_owned(), None, None)
            }
            WorkspaceError::DuplicateName { .. } => {
                ("duplicate workspace name in config".to_owned(), None, None)
            }
            WorkspaceError::SymlinkRefused { .. } => {
                ("refused symbolic link config path".to_owned(), None, None)
            }
            WorkspaceError::InvalidId { .. }
            | WorkspaceError::InvalidName { .. }
            | WorkspaceError::InvalidField { .. }
            | WorkspaceError::InvalidPath { .. } => {
                ("invalid workspace field in config".to_owned(), None, None)
            }
            _ => ("failed to load workspace config".to_owned(), None, None),
        };

        Self {
            path,
            summary,
            detail: err.to_string(),
            line,
            column,
            preserved_original: true,
        }
    }
}

/// Outcome of loading a workspace registry with safe startup recovery.
///
/// # Examples
///
/// ```
/// use ourio_workspace::{LoadOutcome, WorkspaceRegistry};
///
/// let outcome = LoadOutcome::InitializedEmpty(WorkspaceRegistry::new());
/// assert!(outcome.registry().is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOutcome {
    /// Config file existed and loaded cleanly.
    Loaded(WorkspaceRegistry),
    /// Config file did not exist; initialized an empty registry.
    InitializedEmpty(WorkspaceRegistry),
    /// Config file was invalid; recovered with an empty registry without overwriting disk.
    RecoveredEmpty {
        /// Safe empty fallback registry for startup continuity.
        registry: WorkspaceRegistry,
        /// Structured diagnostic describing why the file could not be loaded.
        diagnostic: ConfigDiagnostic,
    },
}

impl LoadOutcome {
    /// Returns a reference to the resulting [`WorkspaceRegistry`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{LoadOutcome, WorkspaceRegistry};
    ///
    /// let outcome = LoadOutcome::Loaded(WorkspaceRegistry::new());
    /// assert_eq!(outcome.registry().len(), 0);
    /// ```
    #[must_use]
    pub fn registry(&self) -> &WorkspaceRegistry {
        match self {
            Self::Loaded(reg)
            | Self::InitializedEmpty(reg)
            | Self::RecoveredEmpty { registry: reg, .. } => reg,
        }
    }

    /// Consumes the outcome and returns the resulting [`WorkspaceRegistry`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{LoadOutcome, WorkspaceRegistry};
    ///
    /// let outcome = LoadOutcome::InitializedEmpty(WorkspaceRegistry::new());
    /// let reg = outcome.into_registry();
    /// assert!(reg.is_empty());
    /// ```
    #[must_use]
    pub fn into_registry(self) -> WorkspaceRegistry {
        match self {
            Self::Loaded(reg)
            | Self::InitializedEmpty(reg)
            | Self::RecoveredEmpty { registry: reg, .. } => reg,
        }
    }

    /// Returns the recovery diagnostic if the config failed to load cleanly.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{LoadOutcome, WorkspaceRegistry};
    ///
    /// let outcome = LoadOutcome::Loaded(WorkspaceRegistry::new());
    /// assert!(outcome.diagnostic().is_none());
    /// ```
    #[must_use]
    pub fn diagnostic(&self) -> Option<&ConfigDiagnostic> {
        match self {
            Self::RecoveredEmpty { diagnostic, .. } => Some(diagnostic),
            Self::Loaded(_) | Self::InitializedEmpty(_) => None,
        }
    }
}
