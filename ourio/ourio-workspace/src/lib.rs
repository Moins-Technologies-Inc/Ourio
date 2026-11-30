//! Typed workspace model and atomic TOML persistence for Ourio.
//!
//! `ourio-workspace` provides:
//! - Validated workspace identifiers, appearance metadata, and Zellij/layout bindings.
//! - Ordered [`WorkspaceRegistry`] CRUD, customization, and reorder operations with
//!   strict per-workspace metadata isolation.
//! - Atomic TOML persistence under `$XDG_CONFIG_HOME/ourio/workspaces.toml` with
//!   `0700`/`0600` user-private permissions, symlink refusal, and non-destructive
//!   startup recovery diagnostics.
//!
//! # Examples
//!
//! ```
//! use ourio_workspace::{
//!     LoadOutcome, Workspace, WorkspaceAppearance, WorkspaceId, WorkspaceRegistry,
//!     WorkspaceStore,
//! };
//!
//! let dir = tempfile::tempdir()?;
//! let store = WorkspaceStore::new(dir.path().join("ourio/workspaces.toml"));
//!
//! let mut registry = WorkspaceRegistry::new();
//! let ws = Workspace::new(WorkspaceId::new("work")?, "Work")?
//!     .with_appearance(WorkspaceAppearance {
//!         icon: Some("briefcase".to_owned()),
//!         accent_color: Some("#3b82f6".to_owned()),
//!         theme: Some("ouro-dark".to_owned()),
//!     })?;
//! registry.create(ws)?;
//! store.save(&registry)?;
//!
//! assert_eq!(store.load_or_recover(), LoadOutcome::Loaded(registry));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod error;
mod model;
mod persistence;
mod registry;
mod validation;

pub use crate::error::{ConfigDiagnostic, LoadOutcome, WorkspaceError};
pub use crate::model::{Workspace, WorkspaceAppearance, WorkspaceId, WorkspaceLayout};
pub use crate::persistence::{WorkspaceStore, default_config_path, resolve_config_path};
pub use crate::registry::WorkspaceRegistry;
