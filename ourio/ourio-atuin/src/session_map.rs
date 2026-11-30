//! Ourio-owned sidecar correlation store mapping `ATUIN_SESSION` UUIDs to logical
//! terminal coordinates across Zellij resurrection (OD-4 Option A).
//!
//! # Example
//!
//! ```rust
//! use ourio_atuin::session_map::{HistoryScope, PaneCoordinate, SessionMap};
//!
//! let dir = tempfile::tempdir().expect("tempdir");
//! let mut map = SessionMap::open_or_create(&dir.path().join("session-map.json"))?;
//! let pane = PaneCoordinate {
//!     window_id: "win-1".to_owned(),
//!     workspace_id: "ws-1".to_owned(),
//!     zellij_session: "zj-1".to_owned(),
//!     tab_id: "tab-1".to_owned(),
//!     pane_id: "pane-1".to_owned(),
//! };
//! map.register_session("sess-before", pane.clone(), 1_700_000_000)?;
//! map.register_session("sess-after", pane.clone(), 1_700_000_100)?;
//! assert_eq!(map.sessions_for_scope(&HistoryScope::Pane(pane)).len(), 2);
//! # Ok::<(), ourio_atuin::AtuinError>(())
//! ```

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AtuinError;
use crate::fs_atomic::{read_to_string_nofollow, write_atomic_private};

/// Current on-disk schema version of the Ourio sidecar session map.
pub const SIDECAR_SCHEMA_VERSION: u32 = 1;

/// Logical terminal pane coordinate tracked by Ourio.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneCoordinate {
    /// Ourio window identifier.
    pub window_id: String,
    /// Compositor or Ourio workspace identifier.
    pub workspace_id: String,
    /// Logical Zellij session name or identifier.
    pub zellij_session: String,
    /// Logical tab identifier within the Zellij session.
    pub tab_id: String,
    /// Logical pane identifier within the tab.
    pub pane_id: String,
}

impl PaneCoordinate {
    fn validate(&self) -> Result<(), AtuinError> {
        for (field, value) in [
            ("window_id", self.window_id.as_str()),
            ("workspace_id", self.workspace_id.as_str()),
            ("zellij_session", self.zellij_session.as_str()),
            ("tab_id", self.tab_id.as_str()),
            ("pane_id", self.pane_id.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(AtuinError::InvalidIdentifier { field });
            }
        }
        Ok(())
    }
}

/// History filtering scope derived from logical Ourio/Zellij coordinates.
///
/// [`Self::Pane`], [`Self::Tab`], and [`Self::ZellijSession`] intentionally match
/// by Zellij logical coordinates (`zellij_session`, `tab_id`, `pane_id`) so
/// resurrected sessions keep their history continuity even when re-attached in a
/// different Ourio window or workspace. [`Self::Workspace`] and [`Self::Window`]
/// restrict results to explicit `window_id` / `workspace_id` boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryScope {
    /// Commands run in a single logical pane `(zellij_session, tab_id, pane_id)`
    /// across Zellij resurrections and window/workspace re-attachments.
    Pane(PaneCoordinate),
    /// Commands run in any pane of a logical tab `(zellij_session, tab_id)`.
    Tab {
        /// Window identifier (context metadata; not used to break resurrection continuity).
        window_id: String,
        /// Workspace identifier (context metadata; not used to break resurrection continuity).
        workspace_id: String,
        /// Zellij session identifier.
        zellij_session: String,
        /// Tab identifier.
        tab_id: String,
    },
    /// Commands run in any tab/pane of a logical `zellij_session`.
    ZellijSession {
        /// Window identifier (context metadata; not used to break resurrection continuity).
        window_id: String,
        /// Workspace identifier (context metadata; not used to break resurrection continuity).
        workspace_id: String,
        /// Zellij session identifier.
        zellij_session: String,
    },
    /// Commands run in any session within `(window_id, workspace_id)`.
    Workspace {
        /// Window identifier.
        window_id: String,
        /// Workspace identifier.
        workspace_id: String,
    },
    /// Commands run in any workspace within `window_id`.
    Window {
        /// Window identifier.
        window_id: String,
    },
    /// All Ourio-correlated sessions recorded in [`SessionMap`].
    ///
    /// Returns zero rows when [`SessionMap`] is empty (never falls back to
    /// uncorrelated/foreign history).
    Combined,
    /// Explicit unfiltered global Atuin history across all sessions in `history.db`.
    Global,
}

impl HistoryScope {
    fn matches(&self, coord: &PaneCoordinate) -> bool {
        match self {
            Self::Pane(target) => {
                coord.zellij_session == target.zellij_session
                    && coord.tab_id == target.tab_id
                    && coord.pane_id == target.pane_id
            }
            Self::Tab {
                zellij_session,
                tab_id,
                ..
            } => coord.zellij_session == *zellij_session && coord.tab_id == *tab_id,
            Self::ZellijSession { zellij_session, .. } => coord.zellij_session == *zellij_session,
            Self::Workspace {
                window_id,
                workspace_id,
            } => coord.window_id == *window_id && coord.workspace_id == *workspace_id,
            Self::Window { window_id } => coord.window_id == *window_id,
            Self::Combined | Self::Global => true,
        }
    }
}

/// Single persisted association between a shell `ATUIN_SESSION` UUID and a
/// logical [`PaneCoordinate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMappingRecord {
    /// Shell process `ATUIN_SESSION` UUID.
    pub atuin_session: String,
    /// Logical Ourio/Zellij coordinate that owns this shell process.
    pub coordinate: PaneCoordinate,
    /// Unix timestamp (seconds) when the mapping was recorded.
    pub registered_at_unix_s: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedSessionMap {
    schema_version: u32,
    records: Vec<SessionMappingRecord>,
}

/// Ourio-owned sidecar store mapping `[atuin_session_uuid, ...]` to logical
/// `(window, workspace, zellij_session, tab, pane)` coordinates.
#[derive(Debug, Clone)]
pub struct SessionMap {
    path: PathBuf,
    records: Vec<SessionMappingRecord>,
}

impl SessionMap {
    /// Open an existing sidecar session map or initialize an empty one at `path`.
    ///
    /// Rejects symlinked or `..`-traversing paths, unknown schema versions, and
    /// any deserialized record with empty identifiers. Duplicate `atuin_session`
    /// entries are normalized 1-to-1 (latest record wins).
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::UnsafePath`], [`AtuinError::Io`],
    /// [`AtuinError::SessionMapSerde`], [`AtuinError::UnsupportedSidecarVersion`],
    /// or [`AtuinError::InvalidIdentifier`] on read or validation failure.
    pub fn open_or_create(path: &Path) -> Result<Self, AtuinError> {
        let Some(raw) = read_to_string_nofollow(path)? else {
            return Ok(Self {
                path: path.to_path_buf(),
                records: Vec::new(),
            });
        };

        let persisted: PersistedSessionMap = serde_json::from_str(&raw)?;
        if persisted.schema_version != SIDECAR_SCHEMA_VERSION {
            return Err(AtuinError::UnsupportedSidecarVersion {
                found: persisted.schema_version,
                supported: SIDECAR_SCHEMA_VERSION,
            });
        }

        let mut map = Self {
            path: path.to_path_buf(),
            records: Vec::with_capacity(persisted.records.len()),
        };
        for record in persisted.records {
            map.register_session(
                record.atuin_session,
                record.coordinate,
                record.registered_at_unix_s,
            )?;
        }

        tracing::debug!(
            record_count = map.records.len(),
            schema_version = persisted.schema_version,
            "loaded ourio sidecar session map"
        );

        Ok(map)
    }

    /// Return the backing filesystem path of this sidecar store.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Return all stored mapping records.
    #[must_use]
    pub fn records(&self) -> &[SessionMappingRecord] {
        &self.records
    }

    /// Associate a fresh `ATUIN_SESSION` UUID with a logical [`PaneCoordinate`].
    ///
    /// Enforces a 1-to-1 invariant per `atuin_session` UUID: re-registering the
    /// same `atuin_session` updates its coordinate and timestamp in place so one
    /// shell session never maps to two panes simultaneously. Distinct UUIDs for
    /// the same logical pane are preserved so Zellij resurrection accumulates
    /// session history rather than overwriting it.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::InvalidIdentifier`] if `atuin_session` or any coordinate
    /// field is empty or whitespace-only.
    pub fn register_session(
        &mut self,
        atuin_session: impl Into<String>,
        coordinate: PaneCoordinate,
        now_unix_s: i64,
    ) -> Result<(), AtuinError> {
        let session = atuin_session.into();
        if session.trim().is_empty() {
            return Err(AtuinError::InvalidIdentifier {
                field: "atuin_session",
            });
        }
        coordinate.validate()?;

        if let Some(existing) = self.records.iter_mut().find(|r| r.atuin_session == session) {
            existing.coordinate = coordinate;
            existing.registered_at_unix_s = now_unix_s;
            return Ok(());
        }

        self.records.push(SessionMappingRecord {
            atuin_session: session,
            coordinate,
            registered_at_unix_s: now_unix_s,
        });

        tracing::debug!(
            total_records = self.records.len(),
            "registered atuin session mapping"
        );
        Ok(())
    }

    /// Return all correlated `ATUIN_SESSION` UUIDs matching `scope`, deduplicated
    /// and deterministically ordered.
    #[must_use]
    pub fn sessions_for_scope(&self, scope: &HistoryScope) -> Vec<String> {
        let mut sessions = BTreeSet::new();
        for record in &self.records {
            if scope.matches(&record.coordinate) {
                sessions.insert(record.atuin_session.clone());
            }
        }
        sessions.into_iter().collect()
    }

    /// Persist the session map atomically with `0700` parent dir and `0600` file mode.
    ///
    /// # Errors
    ///
    /// Returns [`AtuinError::UnsafePath`], [`AtuinError::Io`], or
    /// [`AtuinError::SessionMapSerde`] on write failure.
    pub fn save(&self) -> Result<(), AtuinError> {
        let payload = PersistedSessionMap {
            schema_version: SIDECAR_SCHEMA_VERSION,
            records: self.records.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&payload)?;
        write_atomic_private(&self.path, &bytes)?;
        tracing::debug!(
            record_count = self.records.len(),
            "saved ourio sidecar session map"
        );
        Ok(())
    }
}
