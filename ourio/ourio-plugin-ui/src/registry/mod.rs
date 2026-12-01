//! Bounded, sanitized host-side registry for all 9 `ourio.ui.v1` native UI surfaces.

mod apply;

use std::collections::BTreeMap;

use ourio_plugin_bridge::{AuthorizedRequest, MAX_ENVELOPE_BYTES, ScopedSurfaceId};

use crate::error::{SurfaceKind, UiSurfaceError};
use crate::surfaces::{
    CommandPaletteEntry, DesktopNotification, FilePickerRequest, InvocationContext,
    NativeDialog, NativeMenu, SidebarPanel, StatusWidget, SurfaceCounts, ThemeExtension,
    ToolbarButton, UiSurfaceEvent, WorkspaceActionInvocation, dialog_bytes,
    file_picker_bytes, menu_bytes, notification_bytes, workspace_action_invocation_bytes,
};

/// Per-plugin bounded resource quotas enforced by [`PluginUiRegistry`].
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::SurfaceQuotas;
///
/// let quotas = SurfaceQuotas::default();
/// assert_eq!(quotas.max_items_per_surface, 16);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceQuotas {
    /// Maximum items a single plugin may hold per surface kind.
    pub max_items_per_surface: usize,
    /// Maximum wire payload size (clamped to [`MAX_ENVELOPE_BYTES`]).
    pub max_payload_bytes: usize,
    /// Maximum cumulative UTF-8 text and ID bytes a single plugin may store across all surfaces.
    pub max_plugin_bytes: usize,
}

impl Default for SurfaceQuotas {
    fn default() -> Self {
        Self {
            max_items_per_surface: 16,
            max_payload_bytes: MAX_ENVELOPE_BYTES,
            max_plugin_bytes: 128 * 1024,
        }
    }
}

/// Host-side registry owning all 9 native `ourio.ui.v1` UI surfaces.
///
/// Every surface entry is keyed by host-verified [`ScopedSurfaceId`] or
/// `plugin_id`, preventing cross-plugin collisions and allowing immediate O(N)
/// teardown on plugin unregister or bridge disable.
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::{PluginUiRegistry, SurfaceQuotas};
///
/// let registry = PluginUiRegistry::new(SurfaceQuotas::default());
/// assert_eq!(registry.counts().total(), 0);
/// ```
#[derive(Debug, Default, Clone)]
pub struct PluginUiRegistry {
    pub(crate) quotas: SurfaceQuotas,
    pub(crate) menus: BTreeMap<ScopedSurfaceId, NativeMenu>,
    pub(crate) dialogs: BTreeMap<ScopedSurfaceId, NativeDialog>,
    pub(crate) toolbar_buttons: BTreeMap<ScopedSurfaceId, ToolbarButton>,
    pub(crate) sidebar_panels: BTreeMap<ScopedSurfaceId, SidebarPanel>,
    pub(crate) status_widgets: BTreeMap<ScopedSurfaceId, StatusWidget>,
    pub(crate) command_palette_entries: BTreeMap<ScopedSurfaceId, CommandPaletteEntry>,
    pub(crate) notifications: BTreeMap<String, Vec<DesktopNotification>>,
    pub(crate) file_pickers: BTreeMap<ScopedSurfaceId, FilePickerRequest>,
    pub(crate) workspace_actions: BTreeMap<String, Vec<WorkspaceActionInvocation>>,
    pub(crate) theme_extensions: BTreeMap<ScopedSurfaceId, ThemeExtension>,
    pub(crate) plugin_bytes: BTreeMap<String, usize>,
}

impl PluginUiRegistry {
    /// Creates an empty registry with the given per-plugin [`SurfaceQuotas`],
    /// clamping `max_payload_bytes` to [`MAX_ENVELOPE_BYTES`].
    #[must_use]
    pub fn new(mut quotas: SurfaceQuotas) -> Self {
        quotas.max_payload_bytes = quotas.max_payload_bytes.min(MAX_ENVELOPE_BYTES);
        Self {
            quotas,
            ..Self::default()
        }
    }

    /// Returns the configured per-plugin [`SurfaceQuotas`].
    #[must_use]
    pub const fn quotas(&self) -> SurfaceQuotas {
        self.quotas
    }

    /// Applies an [`AuthorizedRequest`] from `ourio-plugin-bridge` to the registry,
    /// enforcing interactive confirmation guards, ANSI/C1/Bidi sanitization,
    /// identifier/collection validation, semantic theme token validation, and
    /// per-plugin quotas.
    ///
    /// # Errors
    ///
    /// Returns [`UiSurfaceError`] if:
    /// - an elevated dialog or file picker is invoked from [`InvocationContext::Background`],
    /// - any identifier, collection size, or uniqueness invariant fails validation,
    /// - a theme token uses a disallowed key or non-hex color value,
    /// - a required display field becomes empty or invisible-only after sanitization,
    /// - an update targets an unregistered sidebar panel,
    /// - per-plugin item count or byte quotas would be exceeded, or
    /// - the request is a non-UI capability request.
    pub fn apply_authorized(
        &mut self,
        authorized: &AuthorizedRequest,
        context: InvocationContext,
    ) -> Result<UiSurfaceEvent, UiSurfaceError> {
        let staged = self.stage_authorized(authorized, context)?;
        Ok(self.commit_staged(staged))
    }

    /// Removes ALL UI contributions belonging to `plugin_id` across all 9 surfaces,
    /// returning the total number of removed items.
    pub fn unregister_plugin(&mut self, plugin_id: &str) -> usize {
        let mut removed = 0_usize;
        removed =
            removed.saturating_add(retain_other_plugins(&mut self.menus, plugin_id));
        removed =
            removed.saturating_add(retain_other_plugins(&mut self.dialogs, plugin_id));
        removed = removed
            .saturating_add(retain_other_plugins(&mut self.toolbar_buttons, plugin_id));
        removed = removed
            .saturating_add(retain_other_plugins(&mut self.sidebar_panels, plugin_id));
        removed = removed
            .saturating_add(retain_other_plugins(&mut self.status_widgets, plugin_id));
        removed = removed.saturating_add(retain_other_plugins(
            &mut self.command_palette_entries,
            plugin_id,
        ));
        removed = removed
            .saturating_add(retain_other_plugins(&mut self.file_pickers, plugin_id));
        removed = removed
            .saturating_add(retain_other_plugins(&mut self.theme_extensions, plugin_id));
        if let Some(items) = self.notifications.remove(plugin_id) {
            removed = removed.saturating_add(items.len());
        }
        if let Some(items) = self.workspace_actions.remove(plugin_id) {
            removed = removed.saturating_add(items.len());
        }
        self.plugin_bytes.remove(plugin_id);
        removed
    }

    /// Removes ALL UI contributions for ALL plugins across all 9 surfaces,
    /// returning the total number of removed items.
    pub fn clear_all(&mut self) -> usize {
        let removed = self.counts().total();
        self.menus.clear();
        self.dialogs.clear();
        self.toolbar_buttons.clear();
        self.sidebar_panels.clear();
        self.status_widgets.clear();
        self.command_palette_entries.clear();
        self.notifications.clear();
        self.file_pickers.clear();
        self.workspace_actions.clear();
        self.theme_extensions.clear();
        self.plugin_bytes.clear();
        removed
    }

    /// Consumes the oldest queued desktop notification for `plugin_id`,
    /// refunding its tracked byte quota.
    pub fn pop_notification(&mut self, plugin_id: &str) -> Option<DesktopNotification> {
        let queue = self.notifications.get_mut(plugin_id)?;
        if queue.is_empty() {
            return None;
        }
        let item = queue.remove(0);
        if queue.is_empty() {
            self.notifications.remove(plugin_id);
        }
        self.refund_plugin_bytes(plugin_id, notification_bytes(&item));
        Some(item)
    }

    /// Dismisses a specific queued desktop notification for `plugin_id` by
    /// `request_id`, refunding its tracked byte quota.
    pub fn dismiss_notification(
        &mut self,
        plugin_id: &str,
        request_id: &str,
    ) -> Option<DesktopNotification> {
        let queue = self.notifications.get_mut(plugin_id)?;
        let pos = queue.iter().position(|n| n.request_id == request_id)?;
        let item = queue.remove(pos);
        if queue.is_empty() {
            self.notifications.remove(plugin_id);
        }
        self.refund_plugin_bytes(plugin_id, notification_bytes(&item));
        Some(item)
    }

    /// Consumes the oldest queued workspace action invocation for `plugin_id`,
    /// refunding its tracked byte quota.
    pub fn take_workspace_action(
        &mut self,
        plugin_id: &str,
    ) -> Option<WorkspaceActionInvocation> {
        let queue = self.workspace_actions.get_mut(plugin_id)?;
        if queue.is_empty() {
            return None;
        }
        let item = queue.remove(0);
        if queue.is_empty() {
            self.workspace_actions.remove(plugin_id);
        }
        self.refund_plugin_bytes(plugin_id, workspace_action_invocation_bytes(&item));
        Some(item)
    }

    /// Dismisses a specific queued workspace action invocation for `plugin_id`
    /// by `request_id`, refunding its tracked byte quota.
    pub fn dismiss_workspace_action(
        &mut self,
        plugin_id: &str,
        request_id: &str,
    ) -> Option<WorkspaceActionInvocation> {
        let queue = self.workspace_actions.get_mut(plugin_id)?;
        let pos = queue.iter().position(|a| a.request_id == request_id)?;
        let item = queue.remove(pos);
        if queue.is_empty() {
            self.workspace_actions.remove(plugin_id);
        }
        self.refund_plugin_bytes(plugin_id, workspace_action_invocation_bytes(&item));
        Some(item)
    }

    /// Dismisses an active native dialog by scoped ID, refunding its tracked byte quota.
    pub fn dismiss_dialog(&mut self, id: &ScopedSurfaceId) -> Option<NativeDialog> {
        let removed = self.dialogs.remove(id)?;
        self.refund_plugin_bytes(&removed.id.plugin_id, dialog_bytes(&removed));
        Some(removed)
    }

    /// Dismisses an active native menu by scoped ID, refunding its tracked byte quota.
    pub fn dismiss_menu(&mut self, id: &ScopedSurfaceId) -> Option<NativeMenu> {
        let removed = self.menus.remove(id)?;
        self.refund_plugin_bytes(&removed.id.plugin_id, menu_bytes(&removed));
        Some(removed)
    }

    /// Dismisses an active native file picker request by scoped ID, refunding
    /// its tracked byte quota.
    pub fn dismiss_file_picker(
        &mut self,
        id: &ScopedSurfaceId,
    ) -> Option<FilePickerRequest> {
        let removed = self.file_pickers.remove(id)?;
        self.refund_plugin_bytes(&removed.id.plugin_id, file_picker_bytes(&removed));
        Some(removed)
    }

    /// Returns a snapshot of active item counts across all 9 native UI surfaces.
    #[must_use]
    pub fn counts(&self) -> SurfaceCounts {
        SurfaceCounts {
            menus: self.menus.len(),
            dialogs: self.dialogs.len(),
            toolbar_buttons: self.toolbar_buttons.len(),
            sidebar_panels: self.sidebar_panels.len(),
            status_widgets: self.status_widgets.len(),
            command_palette_entries: self.command_palette_entries.len(),
            notifications: self
                .notifications
                .values()
                .fold(0_usize, |acc, v| acc.saturating_add(v.len())),
            file_pickers: self.file_pickers.len(),
            workspace_actions: self
                .workspace_actions
                .values()
                .fold(0_usize, |acc, v| acc.saturating_add(v.len())),
            theme_extensions: self.theme_extensions.len(),
        }
    }

    /// Returns the cumulative stored UTF-8 text and ID bytes tracked for `plugin_id`.
    #[must_use]
    pub fn plugin_byte_usage(&self, plugin_id: &str) -> usize {
        self.plugin_bytes.get(plugin_id).copied().unwrap_or(0)
    }

    /// Looks up a registered native menu by scoped ID.
    #[must_use]
    pub fn menu(&self, id: &ScopedSurfaceId) -> Option<&NativeMenu> {
        self.menus.get(id)
    }

    /// Looks up a registered native dialog by scoped ID.
    #[must_use]
    pub fn dialog(&self, id: &ScopedSurfaceId) -> Option<&NativeDialog> {
        self.dialogs.get(id)
    }

    /// Looks up a registered toolbar button by scoped ID.
    #[must_use]
    pub fn toolbar_button(&self, id: &ScopedSurfaceId) -> Option<&ToolbarButton> {
        self.toolbar_buttons.get(id)
    }

    /// Looks up a registered sidebar panel by scoped ID.
    #[must_use]
    pub fn sidebar_panel(&self, id: &ScopedSurfaceId) -> Option<&SidebarPanel> {
        self.sidebar_panels.get(id)
    }

    /// Looks up a registered status widget by scoped ID.
    #[must_use]
    pub fn status_widget(&self, id: &ScopedSurfaceId) -> Option<&StatusWidget> {
        self.status_widgets.get(id)
    }

    /// Looks up a registered command palette entry by scoped ID.
    #[must_use]
    pub fn command_palette_entry(
        &self,
        id: &ScopedSurfaceId,
    ) -> Option<&CommandPaletteEntry> {
        self.command_palette_entries.get(id)
    }

    /// Returns queued desktop notifications for `plugin_id`.
    #[must_use]
    pub fn notifications_for(&self, plugin_id: &str) -> &[DesktopNotification] {
        self.notifications.get(plugin_id).map_or(&[], Vec::as_slice)
    }

    /// Looks up a registered file picker request by scoped ID.
    #[must_use]
    pub fn file_picker(&self, id: &ScopedSurfaceId) -> Option<&FilePickerRequest> {
        self.file_pickers.get(id)
    }

    /// Returns recorded workspace actions for `plugin_id`.
    #[must_use]
    pub fn workspace_actions_for(&self, plugin_id: &str) -> &[WorkspaceActionInvocation] {
        self.workspace_actions
            .get(plugin_id)
            .map_or(&[], Vec::as_slice)
    }

    /// Looks up a registered theme extension by scoped ID.
    #[must_use]
    pub fn theme_extension(&self, id: &ScopedSurfaceId) -> Option<&ThemeExtension> {
        self.theme_extensions.get(id)
    }

    pub(crate) fn check_map_quota<T>(
        &self,
        map: &BTreeMap<ScopedSurfaceId, T>,
        plugin_id: &str,
        surface: SurfaceKind,
    ) -> Result<(), UiSurfaceError> {
        let count = map.keys().filter(|k| k.plugin_id == plugin_id).count();
        if count >= self.quotas.max_items_per_surface {
            return Err(UiSurfaceError::QuotaExceeded {
                plugin_id: plugin_id.to_owned(),
                surface,
                count,
                limit: self.quotas.max_items_per_surface,
            });
        }
        Ok(())
    }

    pub(crate) fn projected_plugin_bytes(
        &self,
        plugin_id: &str,
        old_bytes: usize,
        new_bytes: usize,
    ) -> Result<usize, UiSurfaceError> {
        let current = self.plugin_byte_usage(plugin_id);
        let projected = current.saturating_sub(old_bytes).saturating_add(new_bytes);
        if projected > self.quotas.max_plugin_bytes {
            return Err(UiSurfaceError::PluginByteQuotaExceeded {
                plugin_id: plugin_id.to_owned(),
                bytes: projected,
                limit: self.quotas.max_plugin_bytes,
            });
        }
        Ok(projected)
    }

    pub(crate) fn set_plugin_bytes(&mut self, plugin_id: &str, bytes: usize) {
        if bytes == 0 {
            self.plugin_bytes.remove(plugin_id);
        } else {
            self.plugin_bytes.insert(plugin_id.to_owned(), bytes);
        }
    }

    fn refund_plugin_bytes(&mut self, plugin_id: &str, bytes: usize) {
        let next = self.plugin_byte_usage(plugin_id).saturating_sub(bytes);
        self.set_plugin_bytes(plugin_id, next);
    }
}

fn retain_other_plugins<T>(
    map: &mut BTreeMap<ScopedSurfaceId, T>,
    plugin_id: &str,
) -> usize {
    let before = map.len();
    map.retain(|k, _| k.plugin_id != plugin_id);
    before.saturating_sub(map.len())
}
