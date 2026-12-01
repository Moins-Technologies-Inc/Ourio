//! Native sidebar workspace switcher, fuzzy overview, and unified `OurioPicker`
//! compatibility engine for Ourio.
//!
//! `ourio-switcher` provides:
//! - [`SidebarState`] and [`SidebarMode`] (`Expanded`, `Compact`, `Hidden`) with
//!   live workspace/session/tab counts, active highlights, and unread attention badges.
//! - [`SwitcherEventChannel`], a bounded non-blocking `sync_channel` wrapper so
//!   background Zellij/workspace snapshots never block PTY input or 120Hz+ rendering.
//! - [`WorkspaceOverview`] with deterministic Unicode case-insensitive fuzzy
//!   filtering, keyboard-first navigation, and full ECMA-48/C1/Bidi/zero-width
//!   label sanitization.
//! - [`PickerAdapter`] unifying embedded [`PickerMode::NativeSwitcher`] and
//!   standalone [`PickerMode::StandaloneCli`] workflows over one shared model.
//!
//! # Examples
//!
//! ```
//! use ourio_switcher::{
//!     PickerAdapter, PickerExecutionPlan, PickerMode, PickerWorkflow, SidebarMode, SidebarState,
//! };
//!
//! let mut sidebar = SidebarState::new(SidebarMode::Expanded);
//! assert_eq!(sidebar.toggle(), SidebarMode::Compact);
//!
//! let adapter = PickerAdapter::new(PickerMode::StandaloneCli);
//! assert_eq!(
//!     adapter.plan_workflow(&PickerWorkflow::OpenPlainShell)?,
//!     PickerExecutionPlan::ExecPlainShell
//! );
//! # Ok::<(), ourio_switcher::SwitcherError>(())
//! ```

mod channel;
mod error;
mod model;
mod overview;
mod picker;
mod sanitize;
mod sidebar;

pub use crate::channel::{
    SwitcherEvent, SwitcherEventChannel, SwitcherEventReceiver, SwitcherEventSender,
};
pub use crate::error::SwitcherError;
pub use crate::model::{
    AttentionCounts, SessionLifecycle, SessionSnapshot, SwitcherSnapshot,
    WorkspaceSnapshot,
};
pub use crate::overview::{
    OverviewAction, OverviewItem, OverviewItemKind, OverviewKey, WorkspaceOverview,
    fuzzy_score,
};
pub use crate::picker::{
    PickerAdapter, PickerCommandSpec, PickerExecutionPlan, PickerMode, PickerWorkflow,
};
pub use crate::sanitize::{MAX_SESSION_NAME_LEN, sanitize_label, validate_session_name};
pub use crate::sidebar::{SidebarEntry, SidebarMode, SidebarState, SidebarSummary};
