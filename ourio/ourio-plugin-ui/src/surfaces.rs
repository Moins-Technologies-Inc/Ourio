//! Host-side data models for all 9 `ourio.ui.v1` native UI surfaces.

use ourio_plugin_bridge::{
    DialogAction, FilePickerScope, MenuItem, NotificationUrgency, ScopedSurfaceId,
    ThemeToken, WorkspaceActionKind,
};

use crate::error::SurfaceKind;

/// Execution context for a native UI surface request.
///
/// Surfaces with elevated security impact — specifically native file pickers
/// (always) and elevated dialogs — require [`InvocationContext::Interactive`]
/// and fail closed under [`InvocationContext::Background`].
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::InvocationContext;
///
/// assert_ne!(InvocationContext::Interactive, InvocationContext::Background);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InvocationContext {
    /// Triggered directly by an explicit interactive user gesture/confirmation.
    Interactive,
    /// Triggered from non-interactive or background plugin execution.
    Background,
}

/// Surface 1a: Host-managed native menu contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeMenu {
    /// Host-scoped surface identifier (`plugin_id/menu_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized menu title.
    pub title: String,
    /// Sanitized menu items.
    pub items: Vec<MenuItem>,
}

/// Surface 1b: Host-managed native dialog contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeDialog {
    /// Host-scoped surface identifier (`plugin_id/dialog_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized dialog title.
    pub title: String,
    /// Sanitized dialog body text.
    pub body: String,
    /// Sanitized action buttons.
    pub actions: Vec<DialogAction>,
    /// Whether this dialog requested elevated presentation (requires interactive trigger).
    pub elevated: bool,
    /// Always `true` per `ourio-plugin-bridge` `OD-7` consent policy.
    pub requires_user_consent: bool,
}

/// Surface 2: Host-managed native toolbar button contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolbarButton {
    /// Host-scoped surface identifier (`plugin_id/button_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized button label.
    pub label: String,
    /// Optional sanitized tooltip text.
    pub tooltip: Option<String>,
    /// Optional validated icon identifier.
    pub icon: Option<String>,
}

/// Surface 3: Host-managed custom sidebar panel contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarPanel {
    /// Host-scoped surface identifier (`plugin_id/panel_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized panel title.
    pub title: String,
    /// Optional validated icon identifier.
    pub icon: Option<String>,
    /// Sanitized multi-line panel body content.
    pub body: String,
}

/// Surface 4: Host-managed native status bar widget contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusWidget {
    /// Host-scoped surface identifier (`plugin_id/widget_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized status text.
    pub text: String,
    /// Optional sanitized hover tooltip.
    pub tooltip: Option<String>,
}

/// Surface 5: Host-managed command palette entry contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPaletteEntry {
    /// Host-scoped surface identifier (`plugin_id/entry_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized entry title.
    pub title: String,
    /// Optional sanitized subtitle.
    pub subtitle: Option<String>,
}

/// Surface 6: Host-managed desktop notification emitted by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopNotification {
    /// Host-verified owning plugin identifier.
    pub plugin_id: String,
    /// Request correlation identifier.
    pub request_id: String,
    /// Sanitized notification title.
    pub title: String,
    /// Sanitized notification body.
    pub body: String,
    /// Urgency level (`Critical` requires explicit user consent).
    pub urgency: NotificationUrgency,
    /// Whether the host must obtain explicit user consent before displaying.
    pub requires_user_consent: bool,
}

/// Surface 7: Host-managed native file picker request (always interactive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePickerRequest {
    /// Host-scoped surface identifier (`plugin_id/picker_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized picker title.
    pub title: String,
    /// Workspace vs full-filesystem scope.
    pub scope: FilePickerScope,
    /// Whether multi-file selection is enabled.
    pub multiple: bool,
}

/// Surface 8: Host-managed custom workspace action invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceActionInvocation {
    /// Host-verified owning plugin identifier.
    pub plugin_id: String,
    /// Request correlation identifier.
    pub request_id: String,
    /// Validated workspace action kind.
    pub action: WorkspaceActionKind,
}

/// Surface 9: Host-managed validated semantic theme extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeExtension {
    /// Host-scoped surface identifier (`plugin_id/theme_id`).
    pub id: ScopedSurfaceId,
    /// Sanitized theme extension display name.
    pub name: String,
    /// Validated semantic token overrides (`#RGB`/`#RRGGBB`/`#RRGGBBAA` only).
    pub tokens: Vec<ThemeToken>,
}

/// Host render-loop event emitted when a native UI surface is registered,
/// updated, evicted, or cleared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiSurfaceEvent {
    /// Native menu presented or updated.
    MenuShown(NativeMenu),
    /// Native dialog presented or updated.
    DialogShown(NativeDialog),
    /// Toolbar button created or updated.
    ToolbarButtonSet(ToolbarButton),
    /// Sidebar panel registered or updated.
    SidebarPanelUpdated(SidebarPanel),
    /// Status bar widget created or updated.
    StatusWidgetSet(StatusWidget),
    /// Command palette entry registered or updated.
    CommandPaletteEntrySet(CommandPaletteEntry),
    /// Desktop notification queued.
    NotificationQueued(DesktopNotification),
    /// Native file picker opened (after interactive verification).
    FilePickerOpened(FilePickerRequest),
    /// Workspace action invoked.
    WorkspaceActionInvoked(WorkspaceActionInvocation),
    /// Semantic theme extension registered or updated.
    ThemeExtensionRegistered(ThemeExtension),
    /// All native UI surfaces owned by `plugin_id` were removed.
    PluginSurfacesRemoved {
        /// Host-verified plugin identifier whose surfaces were removed.
        plugin_id: String,
    },
    /// All native UI surfaces for all plugins were cleared (bridge disabled).
    AllSurfacesCleared,
}

impl UiSurfaceEvent {
    /// Returns the host-verified owning plugin identifier for this event, or
    /// `None` for bridge-wide events such as [`Self::AllSurfacesCleared`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_plugin_bridge::ScopedSurfaceId;
    /// use ourio_plugin_ui::{StatusWidget, UiSurfaceEvent};
    ///
    /// let ev = UiSurfaceEvent::StatusWidgetSet(StatusWidget {
    ///     id: ScopedSurfaceId::new("plugin.demo", "w1"),
    ///     text: "OK".to_owned(),
    ///     tooltip: None,
    /// });
    /// assert_eq!(ev.plugin_id(), Some("plugin.demo"));
    /// assert_eq!(UiSurfaceEvent::AllSurfacesCleared.plugin_id(), None);
    /// ```
    #[must_use]
    pub fn plugin_id(&self) -> Option<&str> {
        match self {
            Self::MenuShown(m) => Some(&m.id.plugin_id),
            Self::DialogShown(d) => Some(&d.id.plugin_id),
            Self::ToolbarButtonSet(b) => Some(&b.id.plugin_id),
            Self::SidebarPanelUpdated(p) => Some(&p.id.plugin_id),
            Self::StatusWidgetSet(w) => Some(&w.id.plugin_id),
            Self::CommandPaletteEntrySet(e) => Some(&e.id.plugin_id),
            Self::NotificationQueued(n) => Some(&n.plugin_id),
            Self::FilePickerOpened(f) => Some(&f.id.plugin_id),
            Self::WorkspaceActionInvoked(a) => Some(&a.plugin_id),
            Self::ThemeExtensionRegistered(t) => Some(&t.id.plugin_id),
            Self::PluginSurfacesRemoved { plugin_id } => Some(plugin_id.as_str()),
            Self::AllSurfacesCleared => None,
        }
    }

    /// Returns the [`SurfaceKind`] corresponding to this event, or `None` for
    /// lifecycle teardown events.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_plugin_bridge::ScopedSurfaceId;
    /// use ourio_plugin_ui::{StatusWidget, SurfaceKind, UiSurfaceEvent};
    ///
    /// let ev = UiSurfaceEvent::StatusWidgetSet(StatusWidget {
    ///     id: ScopedSurfaceId::new("plugin.demo", "w1"),
    ///     text: "OK".to_owned(),
    ///     tooltip: None,
    /// });
    /// assert_eq!(ev.surface_kind(), Some(SurfaceKind::StatusWidget));
    /// assert_eq!(UiSurfaceEvent::AllSurfacesCleared.surface_kind(), None);
    /// ```
    #[must_use]
    pub const fn surface_kind(&self) -> Option<SurfaceKind> {
        match self {
            Self::MenuShown(_) => Some(SurfaceKind::Menu),
            Self::DialogShown(_) => Some(SurfaceKind::Dialog),
            Self::ToolbarButtonSet(_) => Some(SurfaceKind::ToolbarButton),
            Self::SidebarPanelUpdated(_) => Some(SurfaceKind::SidebarPanel),
            Self::StatusWidgetSet(_) => Some(SurfaceKind::StatusWidget),
            Self::CommandPaletteEntrySet(_) => Some(SurfaceKind::CommandPalette),
            Self::NotificationQueued(_) => Some(SurfaceKind::Notification),
            Self::FilePickerOpened(_) => Some(SurfaceKind::FilePicker),
            Self::WorkspaceActionInvoked(_) => Some(SurfaceKind::WorkspaceAction),
            Self::ThemeExtensionRegistered(_) => Some(SurfaceKind::ThemeExtension),
            Self::PluginSurfacesRemoved { .. } | Self::AllSurfacesCleared => None,
        }
    }
}

/// Snapshot of active item counts across all 9 native UI surfaces.
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::SurfaceCounts;
///
/// let counts = SurfaceCounts::default();
/// assert_eq!(counts.total(), 0);
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceCounts {
    /// Active native menus (surface 1a).
    pub menus: usize,
    /// Active native dialogs (surface 1b).
    pub dialogs: usize,
    /// Active toolbar buttons (surface 2).
    pub toolbar_buttons: usize,
    /// Active sidebar panels (surface 3).
    pub sidebar_panels: usize,
    /// Active status bar widgets (surface 4).
    pub status_widgets: usize,
    /// Active command palette entries (surface 5).
    pub command_palette_entries: usize,
    /// Active queued desktop notifications (surface 6).
    pub notifications: usize,
    /// Active file picker requests (surface 7).
    pub file_pickers: usize,
    /// Recorded workspace action invocations (surface 8).
    pub workspace_actions: usize,
    /// Active validated theme extensions (surface 9).
    pub theme_extensions: usize,
}

impl SurfaceCounts {
    /// Returns the sum of active items across every native UI surface.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.menus
            .saturating_add(self.dialogs)
            .saturating_add(self.toolbar_buttons)
            .saturating_add(self.sidebar_panels)
            .saturating_add(self.status_widgets)
            .saturating_add(self.command_palette_entries)
            .saturating_add(self.notifications)
            .saturating_add(self.file_pickers)
            .saturating_add(self.workspace_actions)
            .saturating_add(self.theme_extensions)
    }
}

fn scoped_id_bytes(id: &ScopedSurfaceId) -> usize {
    id.plugin_id.len().saturating_add(id.local_id.len())
}

pub(crate) fn menu_bytes(menu: &NativeMenu) -> usize {
    let items_bytes = menu.items.iter().fold(0_usize, |acc, item| {
        acc.saturating_add(item.item_id.len())
            .saturating_add(item.label.len())
            .saturating_add(item.shortcut.as_ref().map_or(0, String::len))
    });
    scoped_id_bytes(&menu.id)
        .saturating_add(menu.title.len())
        .saturating_add(items_bytes)
}

pub(crate) fn dialog_bytes(dialog: &NativeDialog) -> usize {
    let actions_bytes = dialog.actions.iter().fold(0_usize, |acc, action| {
        acc.saturating_add(action.action_id.len())
            .saturating_add(action.label.len())
    });
    scoped_id_bytes(&dialog.id)
        .saturating_add(dialog.title.len())
        .saturating_add(dialog.body.len())
        .saturating_add(actions_bytes)
}

pub(crate) fn toolbar_bytes(button: &ToolbarButton) -> usize {
    scoped_id_bytes(&button.id)
        .saturating_add(button.label.len())
        .saturating_add(button.tooltip.as_ref().map_or(0, String::len))
        .saturating_add(button.icon.as_ref().map_or(0, String::len))
}

pub(crate) fn panel_bytes(panel: &SidebarPanel) -> usize {
    scoped_id_bytes(&panel.id)
        .saturating_add(panel.title.len())
        .saturating_add(panel.body.len())
        .saturating_add(panel.icon.as_ref().map_or(0, String::len))
}

pub(crate) fn status_bytes(widget: &StatusWidget) -> usize {
    scoped_id_bytes(&widget.id)
        .saturating_add(widget.text.len())
        .saturating_add(widget.tooltip.as_ref().map_or(0, String::len))
}

pub(crate) fn palette_bytes(entry: &CommandPaletteEntry) -> usize {
    scoped_id_bytes(&entry.id)
        .saturating_add(entry.title.len())
        .saturating_add(entry.subtitle.as_ref().map_or(0, String::len))
}

pub(crate) fn notification_bytes(notification: &DesktopNotification) -> usize {
    notification
        .plugin_id
        .len()
        .saturating_add(notification.request_id.len())
        .saturating_add(notification.title.len())
        .saturating_add(notification.body.len())
}

pub(crate) fn file_picker_bytes(picker: &FilePickerRequest) -> usize {
    scoped_id_bytes(&picker.id).saturating_add(picker.title.len())
}

pub(crate) fn workspace_action_invocation_bytes(
    invocation: &WorkspaceActionInvocation,
) -> usize {
    let payload_bytes = match &invocation.action {
        WorkspaceActionKind::SwitchWorkspace { workspace_id } => workspace_id.len(),
        WorkspaceActionKind::FocusPane { .. } => 4,
        WorkspaceActionKind::RunCommand { command_id } => command_id.len(),
        WorkspaceActionKind::RunUserAction { action_id } => action_id.len(),
    };
    invocation
        .plugin_id
        .len()
        .saturating_add(invocation.request_id.len())
        .saturating_add(payload_bytes)
}

pub(crate) fn theme_bytes(extension: &ThemeExtension) -> usize {
    let tokens_bytes = extension.tokens.iter().fold(0_usize, |acc, token| {
        acc.saturating_add(token.key.len())
            .saturating_add(token.value.len())
    });
    scoped_id_bytes(&extension.id)
        .saturating_add(extension.name.len())
        .saturating_add(tokens_bytes)
}
