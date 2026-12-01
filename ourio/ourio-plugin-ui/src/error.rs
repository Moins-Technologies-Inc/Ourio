//! Typed error definitions and surface classification for `ourio-plugin-ui`.

use std::fmt;
use std::time::Duration;

use ourio_plugin_bridge::{BridgeError, ScopedSurfaceId};
use thiserror::Error;

/// Classification of the 9 native `ourio.ui.v1` UI surfaces.
///
/// Menus and dialogs share surface family (1) while remaining distinct
/// variants so interactive confirmation rules and quotas can target each
/// precisely.
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::SurfaceKind;
///
/// assert_eq!(SurfaceKind::FilePicker.as_str(), "file_picker");
/// assert_eq!(SurfaceKind::ThemeExtension.as_str(), "theme_extension");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SurfaceKind {
    /// Native context or action menu (surface 1a).
    Menu,
    /// Native modal or confirmation dialog (surface 1b).
    Dialog,
    /// Native toolbar button (surface 2).
    ToolbarButton,
    /// Custom native sidebar panel (surface 3).
    SidebarPanel,
    /// Native status bar widget (surface 4).
    StatusWidget,
    /// Native command palette entry (surface 5).
    CommandPalette,
    /// Desktop notification (surface 6).
    Notification,
    /// Native file picker dialog (surface 7).
    FilePicker,
    /// Custom workspace action invocation (surface 8).
    WorkspaceAction,
    /// Validated semantic theme extension (surface 9).
    ThemeExtension,
}

impl SurfaceKind {
    /// Returns a static snake_case name for structured audit logs and metrics.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_plugin_ui::SurfaceKind;
    ///
    /// assert_eq!(SurfaceKind::SidebarPanel.as_str(), "sidebar_panel");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Menu => "menu",
            Self::Dialog => "dialog",
            Self::ToolbarButton => "toolbar_button",
            Self::SidebarPanel => "sidebar_panel",
            Self::StatusWidget => "status_widget",
            Self::CommandPalette => "command_palette",
            Self::Notification => "notification",
            Self::FilePicker => "file_picker",
            Self::WorkspaceAction => "workspace_action",
            Self::ThemeExtension => "theme_extension",
        }
    }
}

impl fmt::Display for SurfaceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Reason a plugin was quarantined by the non-blocking isolation policy.
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::QuarantineReason;
///
/// assert_eq!(QuarantineReason::RepeatedTimeouts.as_str(), "repeated_timeouts");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuarantineReason {
    /// Plugin exceeded the dispatch timeout budget repeatedly.
    RepeatedTimeouts,
    /// Plugin caused repeated host surface handler failures.
    RepeatedHandlerErrors,
}

impl QuarantineReason {
    /// Returns a static snake_case tag for structured audit logs.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_plugin_ui::QuarantineReason;
    ///
    /// assert_eq!(
    ///     QuarantineReason::RepeatedHandlerErrors.as_str(),
    ///     "repeated_handler_errors"
    /// );
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RepeatedTimeouts => "repeated_timeouts",
            Self::RepeatedHandlerErrors => "repeated_handler_errors",
        }
    }
}

impl fmt::Display for QuarantineReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Errors produced by the host-side native UI surface registry and dispatcher.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum UiSurfaceError {
    /// Underlying `ourio-plugin-bridge` protocol, validation, or permission failure.
    #[error("plugin bridge rejected request: {0}")]
    Bridge(#[from] BridgeError),
    /// The native plugin UI bridge is currently disabled.
    #[error("native plugin UI bridge is disabled")]
    BridgeDisabled,
    /// Plugin has been quarantined due to repeated timeouts or handler errors.
    #[error("plugin `{plugin_id}` is quarantined ({reason})")]
    PluginQuarantined {
        /// Host-verified plugin identifier.
        plugin_id: String,
        /// Reason the plugin was quarantined.
        reason: QuarantineReason,
    },
    /// Request was a non-UI capability request not handled by the UI surface registry.
    #[error("request kind `{request_kind}` is not a native UI surface")]
    UnsupportedUiSurface {
        /// Static snake_case request kind tag.
        request_kind: &'static str,
    },
    /// Surface requires explicit interactive user action and rejected background invocation.
    #[error(
        "surface `{surface}` for plugin `{plugin_id}` requires explicit interactive user action"
    )]
    InteractiveActionRequired {
        /// Target UI surface kind.
        surface: SurfaceKind,
        /// Host-verified plugin identifier.
        plugin_id: String,
        /// Request correlation identifier.
        request_id: String,
    },
    /// Plugin exceeded its per-surface item count quota.
    #[error("plugin `{plugin_id}` exceeded `{surface}` quota ({count} >= {limit})")]
    QuotaExceeded {
        /// Host-verified plugin identifier.
        plugin_id: String,
        /// Target UI surface kind.
        surface: SurfaceKind,
        /// Current item count for this plugin and surface.
        count: usize,
        /// Configured maximum items per plugin per surface.
        limit: usize,
    },
    /// Plugin exceeded its cumulative stored byte quota across UI surfaces.
    #[error("plugin `{plugin_id}` exceeded total UI byte quota ({bytes} > {limit})")]
    PluginByteQuotaExceeded {
        /// Host-verified plugin identifier.
        plugin_id: String,
        /// Projected total stored bytes for the plugin.
        bytes: usize,
        /// Configured maximum stored bytes per plugin.
        limit: usize,
    },
    /// Update targeted a surface ID that is not registered for the plugin.
    #[error("surface `{surface}` with id `{scoped_id}` was not found")]
    SurfaceNotFound {
        /// Target UI surface kind.
        surface: SurfaceKind,
        /// Host-scoped surface identifier.
        scoped_id: ScopedSurfaceId,
    },
    /// Theme extension contained a disallowed key or non-hex color value.
    #[error("invalid theme extension token: {reason}")]
    InvalidThemeToken {
        /// Static explanation of why the token was rejected.
        reason: &'static str,
    },
    /// Required text field became empty after ANSI/C1/Bidi sanitization.
    #[error("required UI field `{field}` is empty after sanitization")]
    EmptySanitizedText {
        /// Name of the offending field.
        field: &'static str,
    },
    /// Host surface sink exceeded the non-blocking dispatch timeout budget.
    #[error(
        "surface dispatch for plugin `{plugin_id}` timed out ({elapsed:?} > {limit:?})"
    )]
    DispatchTimedOut {
        /// Host-verified plugin identifier.
        plugin_id: String,
        /// Measured or reported elapsed duration.
        elapsed: Duration,
        /// Configured dispatch timeout budget.
        limit: Duration,
    },
    /// Host surface sink reported a handler error during dispatch.
    #[error("surface dispatch handler failed for plugin `{plugin_id}`: {reason}")]
    SinkFailed {
        /// Host-verified plugin identifier.
        plugin_id: String,
        /// Sanitized static/bounded failure reason.
        reason: String,
    },
}
