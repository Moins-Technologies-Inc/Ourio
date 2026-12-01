//! SQLite WAL implementation of [`SessionMapStore`].

mod queries;
mod writes;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};

use crate::error::SessionMapError;
use crate::fs_guard::{enforce_db_and_sidecar_permissions, prepare_db_path, verify_db_identity};
use crate::model::{BindingInput, PredecessorRef, TableColumnInfo, validate_identifier};
use crate::schema::{SCHEMA_VERSION, configure_pragmas, initialize_schema, inspect_schema_columns};

/// Metadata-only SQLite WAL store correlating `ATUIN_SESSION` UUIDs to Ourio
/// windows/workspaces and Zellij sessions/tabs/panes across resurrections.
///
/// # Examples
///
/// ```rust
/// use ourio_session_map::{BindingInput, SessionMapStore};
///
/// let dir = tempfile::tempdir().expect("tempdir");
/// let db_path = dir.path().join("ourio").join("session-map.db");
/// let mut store = SessionMapStore::open(&db_path)?;
/// store.record_binding(&BindingInput {
///     atuin_session_id: "0190a1b2-0001-7000-8000-000000000001".to_owned(),
///     ourio_window_id: "win-1".to_owned(),
///     ourio_workspace_id: "ws-1".to_owned(),
///     zellij_session: "zj-main".to_owned(),
///     zellij_tab_id: "tab-1".to_owned(),
///     zellij_pane_id: "pane-1".to_owned(),
///     created_at_ms: 1_000,
///     last_seen_at_ms: 1_000,
/// })?;
/// let sessions = store.sessions_for_pane("zj-main", "tab-1", "pane-1")?;
/// assert_eq!(sessions, vec!["0190a1b2-0001-7000-8000-000000000001"]);
/// # Ok::<(), ourio_session_map::SessionMapError>(())
/// ```
#[derive(Debug)]
pub struct SessionMapStore {
    conn: Connection,
    db_path: PathBuf,
}

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<SessionMapStore>();
};

impl SessionMapStore {
    /// Open or create the metadata-only SQLite WAL store at `db_path`.
    ///
    /// Enforces absolute non-symlink paths, `0700` parent directory mode,
    /// `0600` database and WAL/SHM/journal sidecar modes, `SQLITE_OPEN_NOFOLLOW`
    /// with post-open `(dev, ino)` verification, and SQLite PRAGMAs
    /// (`WAL`, `foreign_keys = ON`, `busy_timeout = 5000`, `secure_delete = ON`).
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] if path validation, permission enforcement,
    /// SQLite initialization, or schema version validation fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert_eq!(store.journal_mode()?, "wal");
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn open(db_path: &Path) -> Result<Self, SessionMapError> {
        let expected_identity = prepare_db_path(db_path)?;

        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let mut conn = Connection::open_with_flags(db_path, flags)?;
        verify_db_identity(db_path, expected_identity)?;

        configure_pragmas(&conn)?;
        initialize_schema(&mut conn)?;
        enforce_db_and_sidecar_permissions(db_path)?;

        tracing::debug!(
            schema_version = SCHEMA_VERSION,
            "opened ourio session-map store"
        );

        Ok(Self {
            conn,
            db_path: db_path.to_path_buf(),
        })
    }

    /// Record or upsert an `ATUIN_SESSION` binding.
    ///
    /// If `atuin_session_id` already exists, its coordinates and timestamps are
    /// updated while preserving its `lineage_id`. If it is new and shares an
    /// existing `(zellij_session, zellij_tab_id, zellij_pane_id)`, it inherits
    /// the most recent active occupant's `lineage_id`; otherwise a fresh
    /// `lineage_id` is assigned.
    ///
    /// Returns the assigned `lineage_id`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] on validation or SQLite write failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::{BindingInput, SessionMapStore};
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let mut store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// let lineage = store.record_binding(&BindingInput {
    ///     atuin_session_id: "0190a1b2-0001-7000-8000-000000000001".to_owned(),
    ///     ourio_window_id: "win-1".to_owned(),
    ///     ourio_workspace_id: "ws-1".to_owned(),
    ///     zellij_session: "zj-1".to_owned(),
    ///     zellij_tab_id: "tab-1".to_owned(),
    ///     zellij_pane_id: "pane-1".to_owned(),
    ///     created_at_ms: 1_000,
    ///     last_seen_at_ms: 1_100,
    /// })?;
    /// assert!(!lineage.is_empty());
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn record_binding(&mut self, input: &BindingInput) -> Result<String, SessionMapError> {
        let valid = input.validate()?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let lineage_id = writes::upsert_binding_tx(&tx, &valid, None)?;
        tx.commit()?;
        enforce_db_and_sidecar_permissions(&self.db_path)?;

        tracing::debug!(
            atuin_session_id = %valid.atuin_session_id,
            lineage_id = %lineage_id,
            zellij_session = %valid.zellij_session,
            zellij_tab_id = %valid.zellij_tab_id,
            zellij_pane_id = %valid.zellij_pane_id,
            "recorded session binding"
        );

        Ok(lineage_id)
    }

    /// Link a resurrected Zellij pane or session to its predecessor and record
    /// the new `ATUIN_SESSION` binding.
    ///
    /// Pane-level resurrections unify the pane lineage (preserving any children
    /// that already attached before resurrection arrived). Session-level
    /// resurrections record a directed session-level edge without overwriting
    /// or merging unrelated sibling pane lineages.
    ///
    /// Returns the successor's `lineage_id`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError::PredecessorNotFound`] if `predecessor` matches
    /// no existing binding, [`SessionMapError::ResurrectionCycle`] if the link
    /// would create a self-reference or ancestor cycle, or another
    /// [`SessionMapError`] on validation/SQLite failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::{BindingInput, PredecessorRef, SessionMapStore};
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let mut store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// store.record_binding(&BindingInput {
    ///     atuin_session_id: "0190a1b2-0001-7000-8000-000000000001".to_owned(),
    ///     ourio_window_id: "win-1".to_owned(),
    ///     ourio_workspace_id: "ws-1".to_owned(),
    ///     zellij_session: "zj-1".to_owned(),
    ///     zellij_tab_id: "tab-1".to_owned(),
    ///     zellij_pane_id: "pane-old".to_owned(),
    ///     created_at_ms: 1_000,
    ///     last_seen_at_ms: 1_000,
    /// })?;
    /// store.record_resurrection(
    ///     &PredecessorRef::Pane {
    ///         zellij_session: "zj-1".to_owned(),
    ///         zellij_tab_id: "tab-1".to_owned(),
    ///         zellij_pane_id: "pane-old".to_owned(),
    ///     },
    ///     &BindingInput {
    ///         atuin_session_id: "0190a1b2-0002-7000-8000-000000000002".to_owned(),
    ///         ourio_window_id: "win-1".to_owned(),
    ///         ourio_workspace_id: "ws-1".to_owned(),
    ///         zellij_session: "zj-1".to_owned(),
    ///         zellij_tab_id: "tab-1".to_owned(),
    ///         zellij_pane_id: "pane-new".to_owned(),
    ///         created_at_ms: 2_000,
    ///         last_seen_at_ms: 2_000,
    ///     },
    /// )?;
    /// assert_eq!(store.sessions_for_pane("zj-1", "tab-1", "pane-new")?.len(), 2);
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn record_resurrection(
        &mut self,
        predecessor: &PredecessorRef,
        new_binding: &BindingInput,
    ) -> Result<String, SessionMapError> {
        predecessor.validate()?;
        let valid = new_binding.validate()?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let lineage_id = match predecessor {
            PredecessorRef::Pane {
                zellij_session,
                zellij_tab_id,
                zellij_pane_id,
            } => writes::record_pane_resurrection_tx(
                &tx,
                zellij_session,
                zellij_tab_id,
                zellij_pane_id,
                &valid,
            )?,
            PredecessorRef::Session { zellij_session } => {
                writes::record_session_resurrection_tx(&tx, zellij_session, &valid)?
            }
        };

        tx.commit()?;
        enforce_db_and_sidecar_permissions(&self.db_path)?;

        tracing::debug!(
            atuin_session_id = %valid.atuin_session_id,
            lineage_id = %lineage_id,
            successor_zellij_session = %valid.zellij_session,
            successor_zellij_pane_id = %valid.zellij_pane_id,
            "recorded zellij resurrection link"
        );

        Ok(lineage_id)
    }

    /// Return all correlated `ATUIN_SESSION` UUIDs (including pane-resurrected
    /// ancestors) for `(zellij_session, zellij_tab_id, zellij_pane_id)`, ordered
    /// deterministically by `(created_at_ms ASC, atuin_session_id ASC)`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] on invalid identifier or SQLite failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert!(store.sessions_for_pane("zj-1", "tab-1", "pane-1")?.is_empty());
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn sessions_for_pane(
        &self,
        zellij_session: &str,
        zellij_tab_id: &str,
        zellij_pane_id: &str,
    ) -> Result<Vec<String>, SessionMapError> {
        validate_identifier("zellij_session", zellij_session)?;
        validate_identifier("zellij_tab_id", zellij_tab_id)?;
        validate_identifier("zellij_pane_id", zellij_pane_id)?;
        queries::sessions_for_pane(&self.conn, zellij_session, zellij_tab_id, zellij_pane_id)
    }

    /// Return all correlated `ATUIN_SESSION` UUIDs (including pane-resurrected
    /// ancestors) for `(zellij_session, zellij_tab_id)`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] on invalid identifier or SQLite failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert!(store.sessions_for_tab("zj-1", "tab-1")?.is_empty());
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn sessions_for_tab(
        &self,
        zellij_session: &str,
        zellij_tab_id: &str,
    ) -> Result<Vec<String>, SessionMapError> {
        validate_identifier("zellij_session", zellij_session)?;
        validate_identifier("zellij_tab_id", zellij_tab_id)?;
        queries::sessions_for_tab(&self.conn, zellij_session, zellij_tab_id)
    }

    /// Return all correlated `ATUIN_SESSION` UUIDs (including session- and
    /// pane-resurrected ancestors) for `zellij_session`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] on invalid identifier or SQLite failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert!(store.sessions_for_zellij_session("zj-1")?.is_empty());
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn sessions_for_zellij_session(
        &self,
        zellij_session: &str,
    ) -> Result<Vec<String>, SessionMapError> {
        validate_identifier("zellij_session", zellij_session)?;
        queries::sessions_for_zellij_session(&self.conn, zellij_session)
    }

    /// Return all correlated `ATUIN_SESSION` UUIDs (including session- and
    /// pane-resurrected ancestors) for `ourio_workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] on invalid identifier or SQLite failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert!(store.sessions_for_workspace("ws-1")?.is_empty());
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn sessions_for_workspace(
        &self,
        ourio_workspace_id: &str,
    ) -> Result<Vec<String>, SessionMapError> {
        validate_identifier("ourio_workspace_id", ourio_workspace_id)?;
        queries::sessions_for_workspace(&self.conn, ourio_workspace_id)
    }

    /// Return all correlated `ATUIN_SESSION` UUIDs (including session- and
    /// pane-resurrected ancestors) for `ourio_window_id`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] on invalid identifier or SQLite failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert!(store.sessions_for_window("win-1")?.is_empty());
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn sessions_for_window(
        &self,
        ourio_window_id: &str,
    ) -> Result<Vec<String>, SessionMapError> {
        validate_identifier("ourio_window_id", ourio_window_id)?;
        queries::sessions_for_window(&self.conn, ourio_window_id)
    }

    /// Delete bindings whose `last_seen_at_ms` is strictly less than
    /// `cutoff_ms` (cascading to dependent `resurrection_links`).
    ///
    /// Returns the number of deleted bindings.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError`] if `cutoff_ms < 0` or SQLite fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let mut store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert_eq!(store.prune_older_than(1_000)?, 0);
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn prune_older_than(&mut self, cutoff_ms: i64) -> Result<usize, SessionMapError> {
        if cutoff_ms < 0 {
            return Err(SessionMapError::InvalidTimestamp {
                reason: "cutoff_ms must be non-negative",
            });
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = tx.execute(
            "DELETE FROM session_bindings WHERE last_seen_at_ms < ?1",
            params![cutoff_ms],
        )?;
        tx.commit()?;
        enforce_db_and_sidecar_permissions(&self.db_path)?;

        tracing::debug!(
            pruned_bindings = deleted,
            cutoff_ms,
            "pruned expired session bindings"
        );
        Ok(deleted)
    }

    /// Inspect all user tables via `PRAGMA table_info`, returning column
    /// metadata in deterministic `(table_name, column_index)` order.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError::Sqlite`] if querying SQLite metadata fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// let cols = store.inspect_schema_columns()?;
    /// assert!(cols.iter().any(|c| c.table_name == "session_bindings"));
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn inspect_schema_columns(&self) -> Result<Vec<TableColumnInfo>, SessionMapError> {
        inspect_schema_columns(&self.conn)
    }

    /// Return the active SQLite `journal_mode` (lowercased).
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError::Sqlite`] if the PRAGMA query fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert_eq!(store.journal_mode()?, "wal");
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn journal_mode(&self) -> Result<String, SessionMapError> {
        let mode: String = self
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        Ok(mode.to_ascii_lowercase())
    }

    /// Return whether SQLite `foreign_keys` enforcement is active.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError::Sqlite`] if the PRAGMA query fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert!(store.foreign_keys_enabled()?);
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn foreign_keys_enabled(&self) -> Result<bool, SessionMapError> {
        let enabled: i64 = self
            .conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
        Ok(enabled != 0)
    }

    /// Return whether SQLite `secure_delete` is active.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError::Sqlite`] if the PRAGMA query fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert!(store.secure_delete_enabled()?);
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn secure_delete_enabled(&self) -> Result<bool, SessionMapError> {
        let enabled: i64 = self
            .conn
            .pragma_query_value(None, "secure_delete", |row| row.get(0))?;
        Ok(enabled != 0)
    }

    /// Return the configured SQLite `busy_timeout` in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns [`SessionMapError::Sqlite`] if the PRAGMA query fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use ourio_session_map::SessionMapStore;
    ///
    /// let dir = tempfile::tempdir().expect("tempdir");
    /// let store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
    /// assert_eq!(store.busy_timeout_ms()?, 5_000);
    /// # Ok::<(), ourio_session_map::SessionMapError>(())
    /// ```
    pub fn busy_timeout_ms(&self) -> Result<u64, SessionMapError> {
        let timeout: i64 = self
            .conn
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))?;
        u64::try_from(timeout).map_err(|_| SessionMapError::InvalidTimestamp {
            reason: "SQLite busy_timeout returned negative value",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idempotent_resurrection_deduplicates_links_table() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = SessionMapStore::open(&dir.path().join("dedup.db")).expect("open store");

        let b1 = BindingInput {
            atuin_session_id: "0190a1b2-0001-7000-8000-000000000001".to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-1".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
            created_at_ms: 1_000,
            last_seen_at_ms: 1_000,
        };
        let b2 = BindingInput {
            atuin_session_id: "0190a1b2-0002-7000-8000-000000000002".to_owned(),
            ourio_window_id: "win-1".to_owned(),
            ourio_workspace_id: "ws-1".to_owned(),
            zellij_session: "zj-2".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-2".to_owned(),
            created_at_ms: 2_000,
            last_seen_at_ms: 2_000,
        };
        store.record_binding(&b1).expect("record b1");

        let pane_pred = PredecessorRef::Pane {
            zellij_session: "zj-1".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
        };
        store
            .record_resurrection(&pane_pred, &b2)
            .expect("first pane link");
        store
            .record_resurrection(&pane_pred, &b2)
            .expect("duplicate pane link");

        let session_pred = PredecessorRef::Session {
            zellij_session: "zj-1".to_owned(),
        };
        store
            .record_resurrection(&session_pred, &b2)
            .expect("first session link");
        store
            .record_resurrection(&session_pred, &b2)
            .expect("duplicate session link");

        let count: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM resurrection_links", [], |r| r.get(0))
            .expect("count links");
        assert_eq!(
            count, 2,
            "expected 1 pane link + 1 session link after dedup"
        );
    }
}
