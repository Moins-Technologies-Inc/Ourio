//! Embedded Atuin integration for Ourio (OUR-M3-1).
//!
//! This crate implements:
//! - **OD-3 (Option C):** Strictly read-only embedded `atuin-client` query/reader
//!   adapter guarded by a read-only SQLite schema-version and migration-checksum
//!   skew check that fails closed before opening `history.db`, plus a safe
//!   `argv`-only `atuin search --format` CLI fallback for schema-skew recovery.
//! - **OD-4 (Option A):** Ourio-owned sidecar correlation store (`SessionMap`,
//!   `0700`/`0600`, atomic persistence with parent `fsync`) mapping fresh
//!   `ATUIN_SESSION` UUIDs 1-to-1 to `(window, workspace, zellij_session, tab, pane)`
//!   coordinates across Zellij resurrection.
//! - **OD-5 (Option A):** Local-only privacy defaults (`auto_sync = false`,
//!   `update_check = false`, `secrets_filter = true`, `[output]`, `[threads]`,
//!   `[pty_proxy]`, `[ai]`, `[__debug__]` disabled/rejected, zero outbound sync
//!   URLs) and `atuin init fish --disable-up-arrow`.
//!
//! # Privacy
//!
//! Command strings, query strings, and secrets are never emitted to `tracing`
//! events or `Debug` output.

pub mod cli_fallback;
pub mod config;
pub mod error;
mod fs_atomic;
pub mod reader;
pub mod schema;
pub mod session_map;

pub use cli_fallback::{CliAtuinFallback, CliFallbackConfig, CliHistoryEntry};
pub use config::{FISH_INIT_COMMAND, LocalOnlyConfig, ValidatedLocalConfig};
pub use error::AtuinError;
pub use reader::{EmbeddedAtuinReader, HistoryEntry, QueryFilter, ReadOnlyAtuinReader};
pub use schema::{
    EMBEDDED_ATUIN_VERSION, EXPECTED_MIGRATIONS, SchemaReport, SchemaStatus, inspect_history_db,
};
pub use session_map::{HistoryScope, PaneCoordinate, SessionMap, SessionMappingRecord};
