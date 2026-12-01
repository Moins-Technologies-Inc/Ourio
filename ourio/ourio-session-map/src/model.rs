//! Data types and strict metadata validation for [`crate::SessionMapStore`].

use crate::error::SessionMapError;

/// Maximum allowed byte length for metadata identifiers (window, workspace,
/// Zellij session, tab, pane).
pub const MAX_IDENTIFIER_LEN: usize = 256;

/// Input payload for recording or upserting a shell `ATUIN_SESSION` binding.
///
/// Contains strictly metadata identifiers and millisecond epoch timestamps —
/// never command text, terminal output, environment dumps, or secrets.
///
/// # Examples
///
/// ```rust
/// use ourio_session_map::BindingInput;
///
/// let input = BindingInput {
///     atuin_session_id: "0190a1b2-0001-7000-8000-000000000001".to_owned(),
///     ourio_window_id: "win-1".to_owned(),
///     ourio_workspace_id: "ws-1".to_owned(),
///     zellij_session: "zj-main".to_owned(),
///     zellij_tab_id: "tab-1".to_owned(),
///     zellij_pane_id: "pane-1".to_owned(),
///     created_at_ms: 1_700_000_000_000,
///     last_seen_at_ms: 1_700_000_001_000,
/// };
/// assert_eq!(input.ourio_window_id, "win-1");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingInput {
    /// `ATUIN_SESSION` UUID (36-char hyphenated hex or 32-char simple hex).
    pub atuin_session_id: String,
    /// Ourio window identifier.
    pub ourio_window_id: String,
    /// Ourio workspace identifier.
    pub ourio_workspace_id: String,
    /// Zellij session name or identifier.
    pub zellij_session: String,
    /// Zellij tab identifier.
    pub zellij_tab_id: String,
    /// Zellij pane identifier.
    pub zellij_pane_id: String,
    /// Creation timestamp in milliseconds since Unix epoch.
    pub created_at_ms: i64,
    /// Most recent observed timestamp in milliseconds since Unix epoch.
    pub last_seen_at_ms: i64,
}

/// Identifies the pre-resurrection Zellij pane or session being linked to a
/// newly resurrected binding.
///
/// # Examples
///
/// ```rust
/// use ourio_session_map::PredecessorRef;
///
/// let pred = PredecessorRef::Pane {
///     zellij_session: "zj-main".to_owned(),
///     zellij_tab_id: "tab-1".to_owned(),
///     zellij_pane_id: "pane-1".to_owned(),
/// };
/// assert!(matches!(pred, PredecessorRef::Pane { .. }));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PredecessorRef {
    /// Link a specific predecessor pane `(zellij_session, zellij_tab_id, zellij_pane_id)`.
    Pane {
        /// Predecessor Zellij session identifier.
        zellij_session: String,
        /// Predecessor Zellij tab identifier.
        zellij_tab_id: String,
        /// Predecessor Zellij pane identifier.
        zellij_pane_id: String,
    },
    /// Link an entire predecessor Zellij session (`zellij_session`).
    Session {
        /// Predecessor Zellij session identifier.
        zellij_session: String,
    },
}

/// Column metadata returned by [`crate::SessionMapStore::inspect_schema_columns`].
///
/// # Examples
///
/// ```rust
/// use ourio_session_map::TableColumnInfo;
///
/// let info = TableColumnInfo {
///     table_name: "schema_meta".to_owned(),
///     column_name: "key".to_owned(),
///     data_type: "TEXT".to_owned(),
///     not_null: true,
///     primary_key: true,
/// };
/// assert_eq!(info.table_name, "schema_meta");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumnInfo {
    /// SQLite table name.
    pub table_name: String,
    /// SQLite column name.
    pub column_name: String,
    /// Declared SQLite column type.
    pub data_type: String,
    /// Whether the column has a `NOT NULL` constraint.
    pub not_null: bool,
    /// Whether the column is part of the primary key.
    pub primary_key: bool,
}

/// Validated and normalized form of [`BindingInput`].
#[derive(Debug)]
pub(crate) struct ValidatedBinding {
    pub(crate) atuin_session_id: String,
    pub(crate) ourio_window_id: String,
    pub(crate) ourio_workspace_id: String,
    pub(crate) zellij_session: String,
    pub(crate) zellij_tab_id: String,
    pub(crate) zellij_pane_id: String,
    pub(crate) created_at_ms: i64,
    pub(crate) last_seen_at_ms: i64,
}

/// Validate a non-empty bounded metadata identifier with no control characters.
pub(crate) fn validate_identifier(field: &'static str, value: &str) -> Result<(), SessionMapError> {
    if value.trim().is_empty() {
        return Err(SessionMapError::InvalidIdentifier {
            field,
            reason: "must not be empty or whitespace-only",
        });
    }
    if value.len() > MAX_IDENTIFIER_LEN {
        return Err(SessionMapError::InvalidIdentifier {
            field,
            reason: "exceeds maximum length of 256 bytes",
        });
    }
    if value.chars().any(char::is_control) {
        return Err(SessionMapError::InvalidIdentifier {
            field,
            reason: "must not contain control characters",
        });
    }
    Ok(())
}

/// Validate and normalize an `ATUIN_SESSION` UUID string to lowercase.
///
/// Accepts either canonical 36-character hyphenated UUIDs (`8-4-4-4-12` ASCII
/// hex) or 32-character simple hex UUIDs (Atuin's `Uuid::simple` encoding).
pub(crate) fn validate_and_normalize_uuid(raw: &str) -> Result<String, SessionMapError> {
    let bytes = raw.as_bytes();
    let valid = match bytes.len() {
        32 => bytes.iter().all(u8::is_ascii_hexdigit),
        36 => {
            let mut parts = raw.split('-');
            let expected_lens = [8usize, 4, 4, 4, 12];
            let mut ok = true;
            for expected in expected_lens {
                match parts.next() {
                    Some(part)
                        if part.len() == expected
                            && part.as_bytes().iter().all(u8::is_ascii_hexdigit) => {}
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            ok && parts.next().is_none()
        }
        _ => false,
    };

    if !valid {
        return Err(SessionMapError::InvalidUuid {
            reason: "expected 36-char hyphenated hex or 32-char simple hex UUID",
        });
    }

    Ok(raw.to_ascii_lowercase())
}

impl BindingInput {
    /// Validate all fields and normalize `atuin_session_id` to lowercase.
    pub(crate) fn validate(&self) -> Result<ValidatedBinding, SessionMapError> {
        let atuin_session_id = validate_and_normalize_uuid(&self.atuin_session_id)?;
        validate_identifier("ourio_window_id", &self.ourio_window_id)?;
        validate_identifier("ourio_workspace_id", &self.ourio_workspace_id)?;
        validate_identifier("zellij_session", &self.zellij_session)?;
        validate_identifier("zellij_tab_id", &self.zellij_tab_id)?;
        validate_identifier("zellij_pane_id", &self.zellij_pane_id)?;

        if self.created_at_ms < 0 {
            return Err(SessionMapError::InvalidTimestamp {
                reason: "created_at_ms must be non-negative",
            });
        }
        if self.last_seen_at_ms < self.created_at_ms {
            return Err(SessionMapError::InvalidTimestamp {
                reason: "last_seen_at_ms must be >= created_at_ms",
            });
        }

        Ok(ValidatedBinding {
            atuin_session_id,
            ourio_window_id: self.ourio_window_id.clone(),
            ourio_workspace_id: self.ourio_workspace_id.clone(),
            zellij_session: self.zellij_session.clone(),
            zellij_tab_id: self.zellij_tab_id.clone(),
            zellij_pane_id: self.zellij_pane_id.clone(),
            created_at_ms: self.created_at_ms,
            last_seen_at_ms: self.last_seen_at_ms,
        })
    }
}

impl PredecessorRef {
    /// Validate all identifier fields in this predecessor reference.
    pub(crate) fn validate(&self) -> Result<(), SessionMapError> {
        match self {
            Self::Pane {
                zellij_session,
                zellij_tab_id,
                zellij_pane_id,
            } => {
                validate_identifier("zellij_session", zellij_session)?;
                validate_identifier("zellij_tab_id", zellij_tab_id)?;
                validate_identifier("zellij_pane_id", zellij_pane_id)?;
                Ok(())
            }
            Self::Session { zellij_session } => {
                validate_identifier("zellij_session", zellij_session)
            }
        }
    }
}
