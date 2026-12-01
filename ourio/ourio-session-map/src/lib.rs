//! Metadata-only SQLite WAL sidecar correlation store for Ourio.
//!
//! Correlates shell `ATUIN_SESSION` UUIDs to logical Ourio windows, workspaces,
//! and Zellij sessions, tabs, and panes across Zellij kill/resurrect cycles
//! without storing any command text, output, environment dumps, or secrets.
//!
//! # Examples
//!
//! ```rust
//! use ourio_session_map::{BindingInput, SessionMapStore};
//!
//! let dir = tempfile::tempdir().expect("tempdir");
//! let mut store = SessionMapStore::open(&dir.path().join("session-map.db"))?;
//! store.record_binding(&BindingInput {
//!     atuin_session_id: "0190a1b2-0001-7000-8000-000000000001".to_owned(),
//!     ourio_window_id: "win-1".to_owned(),
//!     ourio_workspace_id: "ws-1".to_owned(),
//!     zellij_session: "zj-main".to_owned(),
//!     zellij_tab_id: "tab-1".to_owned(),
//!     zellij_pane_id: "pane-1".to_owned(),
//!     created_at_ms: 1_000,
//!     last_seen_at_ms: 1_000,
//! })?;
//! assert_eq!(store.sessions_for_window("win-1")?.len(), 1);
//! # Ok::<(), ourio_session_map::SessionMapError>(())
//! ```

mod error;
mod fs_guard;
mod model;
mod schema;
mod store;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use error::SessionMapError;
pub use model::{BindingInput, MAX_IDENTIFIER_LEN, PredecessorRef, TableColumnInfo};
pub use schema::SCHEMA_VERSION;
pub use store::SessionMapStore;

/// Resolve the default `$XDG_STATE_HOME/ourio/session-map.db` path from
/// explicit environment values (`XDG_STATE_HOME` with `$HOME/.local/state`
/// fallback) and validate that the resulting path is absolute and traversal-free.
///
/// # Errors
///
/// Returns [`SessionMapError::MissingStateDirectory`] if neither value is
/// provided and non-empty, or [`SessionMapError::UnsafePath`] if the base path
/// is relative, contains `..`, or contains NUL bytes.
///
/// # Examples
///
/// ```rust
/// use ourio_session_map::resolve_db_path;
/// use std::ffi::OsStr;
/// use std::path::PathBuf;
///
/// let path = resolve_db_path(Some(OsStr::new("/srv/state")), None)?;
/// assert_eq!(path, PathBuf::from("/srv/state/ourio/session-map.db"));
/// # Ok::<(), ourio_session_map::SessionMapError>(())
/// ```
pub fn resolve_db_path(
    xdg_state_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, SessionMapError> {
    let base = match xdg_state_home.filter(|v| !v.is_empty()) {
        Some(xdg) => PathBuf::from(xdg),
        None => {
            let home_dir = home
                .filter(|v| !v.is_empty())
                .ok_or(SessionMapError::MissingStateDirectory)?;
            Path::new(home_dir).join(".local").join("state")
        }
    };

    let candidate = base.join("ourio").join("session-map.db");
    fs_guard::validate_safe_absolute_path(&candidate)?;
    Ok(candidate)
}

/// Resolve the default `$XDG_STATE_HOME/ourio/session-map.db` path from the
/// current process environment.
///
/// # Errors
///
/// Returns [`SessionMapError::MissingStateDirectory`] or
/// [`SessionMapError::UnsafePath`] if environment resolution fails validation.
///
/// # Examples
///
/// ```rust
/// use ourio_session_map::default_db_path;
///
/// // Succeeds whenever XDG_STATE_HOME or HOME is an absolute non-symlink path.
/// let _ = default_db_path();
/// ```
pub fn default_db_path() -> Result<PathBuf, SessionMapError> {
    let xdg = std::env::var_os("XDG_STATE_HOME");
    let home = std::env::var_os("HOME");
    resolve_db_path(xdg.as_deref(), home.as_deref())
}
