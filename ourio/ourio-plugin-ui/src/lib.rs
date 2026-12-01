//! Host-side native UI surfaces registry, non-blocking dispatcher, interactive
//! confirmation guard, and semantic theme validator for `ourio.ui.v1`
//! Rio-aware Zellij plugins.
//!
//! Built directly on [`ourio_plugin_bridge`] without duplicating protocol
//! definitions, this crate implements all 9 native `ourio.ui.v1` UI surfaces:
//!
//! 1. Native menus & dialogs (elevated dialogs require interactive user action)
//! 2. Toolbar buttons
//! 3. Custom sidebar panels
//! 4. Status bar widgets
//! 5. Command palette entries
//! 6. Desktop notifications
//! 7. Native file pickers (always require interactive user action)
//! 8. Custom workspace actions
//! 9. Theme extensions (validated semantic token overrides only; never raw CSS)

pub mod dispatcher;
pub mod error;
pub mod registry;
pub mod sanitize;
pub mod surfaces;

pub use dispatcher::{
    DispatchResult, IsolationPolicy, NullUiSink, PluginHealth, PluginUiDispatcher,
    SinkError, UiSurfaceSink,
};
pub use error::{QuarantineReason, SurfaceKind, UiSurfaceError};
pub use registry::{PluginUiRegistry, SurfaceQuotas};
pub use sanitize::{
    is_allowed_semantic_token_key, is_valid_hex_color, sanitize_ui_multiline,
    sanitize_ui_single_line, strip_ansi_escape_sequences, validate_theme_token,
};
pub use surfaces::{
    CommandPaletteEntry, DesktopNotification, FilePickerRequest, InvocationContext,
    NativeDialog, NativeMenu, SidebarPanel, StatusWidget, SurfaceCounts, ThemeExtension,
    ToolbarButton, UiSurfaceEvent, WorkspaceActionInvocation,
};
