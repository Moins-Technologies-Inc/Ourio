//! Unified MIT host facade composing Ourio runtime crates for Linux `rioterm`.
//!
//! Provides:
//! - [`renderframe_bridge::RenderFrameHostBridge`] translating decoded Zellij
//!   `RenderFrame` surfaces, input routing, parity stores, OSC state, and
//!   viewport parking policies into renderer-agnostic [`SugarloafDrawList`].
//! - [`workspace_host::WorkspaceHostController`] coordinating sidebar/overview
//!   switching, scoped history search palette state, and Hermes resurrection
//!   hygiene policy.
//! - [`services_host::OurioHostRuntime`] uniting all Linux host subsystems with
//!   strict `--plain` / fallback inertness and zero-wakeup event-driven design.
//!
//! # Examples
//!
//! ```
//! use ourio_host::{HostRuntimeMode, OurioHostRuntime};
//! use ourio_stack::EffectiveStackMode;
//!
//! let runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
//! assert_eq!(runtime.mode(), HostRuntimeMode::Active);
//! ```

pub mod draw_list;
pub mod renderframe_bridge;
pub mod services_host;
mod settings_apply;
pub mod settings_panel;
mod settings_panel_types;
pub mod transport;
pub mod workspace_host;

use thiserror::Error;

pub use draw_list::{
    DrawCursor, DrawGraphicsPlacement, DrawRect, DrawTextRun, SugarloafDrawList,
};
pub use ourio_renderframe_input::{
    KeyEvent, KeyModifiers, LogicalKey, MouseButton, MouseEventKind, MouseInputEvent,
};
pub use ourio_renderframe_parity::{
    NormalizedSelection, SearchMatch, SearchOptions, SelectionMode,
};
/// The settings adapter, re-exported for the frontend (store, model, redaction).
pub use ourio_settings_adapter;
pub use ourio_switcher::{OverviewKey, SidebarMode};
pub use ourio_viewport_policy::WindowVisibility;
pub use renderframe_bridge::{RenderFrameHostBridge, RoutedKeyInput, RoutedMouseInput};
pub use services_host::{HostRuntimeMode, NoopSniTransport, OurioHostRuntime};
pub use settings_panel::{
    ElevatedConfirmPrompt, PanelInputMode, PanelKey, PanelOutcome, PanelSettingDetail,
    SECTIONS, SectionTab, SettingsPanelState, SettingsRowView,
};
pub use transport::RenderFrameTransportHandle;
pub use workspace_host::{SidebarDock, WorkspaceHostController};

/// Ourio release version, taken from this crate's manifest.
///
/// This is the single source of the version that `ourio --version` prints and
/// that an `ourio-v<version>` release tag names. The upstream Rio workspace
/// version is separate and stays untouched.
///
/// # Examples
///
/// ```
/// let parts: Vec<&str> = ourio_host::OURIO_VERSION.split('.').collect();
/// assert_eq!(parts.len(), 3);
/// assert!(parts.iter().all(|part| part.parse::<u32>().is_ok()));
/// ```
pub const OURIO_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Typed errors returned by `ourio-host` operations.
#[derive(Debug, Error)]
pub enum HostError {
    /// Failed to decode or apply a `RenderFrame` payload.
    #[error("renderframe decode error: {0}")]
    RenderFrameDecode(#[from] ourio_renderframe::error::DecodeError),
    /// Failed to connect or communicate over the live `RenderFrame` IPC socket.
    #[error("renderframe ipc error: {0}")]
    RenderFrameIpc(#[from] ourio_renderframe::error::IpcError),
    /// Viewport policy transition failed.
    #[error("viewport policy error: {0}")]
    ViewportPolicy(#[from] ourio_viewport_policy::ViewportPolicyError),
    /// Deep link validation failed.
    #[error("deep link error: {0}")]
    DeepLink(#[from] ourio_links::DeepLinkError),
}
