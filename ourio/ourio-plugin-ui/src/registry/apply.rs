//! Two-phase staging and commit logic for [`PluginUiRegistry`].
//!
//! Staging performs full defense-in-depth validation, sanitization, and quota
//! projection without mutating registry state, allowing [`crate::PluginUiDispatcher`]
//! to invoke the host [`crate::UiSurfaceSink`] and commit ONLY on timely `Ok(())`.

use std::collections::BTreeSet;

use ourio_plugin_bridge::{
    AuthorizedRequest, BridgeError, DialogAction, FilePickerScope, MAX_BODY_LEN,
    MAX_COLLECTION_ITEMS, MAX_LABEL_LEN, MenuItem, NotificationUrgency, ScopedSurfaceId,
    ThemeToken, UiRequest, WorkspaceActionKind, is_valid_identifier,
};

use crate::error::{SurfaceKind, UiSurfaceError};
use crate::registry::PluginUiRegistry;
use crate::sanitize::{
    has_visible_ui_text, sanitize_ui_multiline, sanitize_ui_single_line,
    validate_theme_token,
};
use crate::surfaces::{
    CommandPaletteEntry, DesktopNotification, FilePickerRequest, InvocationContext,
    NativeDialog, NativeMenu, SidebarPanel, StatusWidget, ThemeExtension, ToolbarButton,
    UiSurfaceEvent, WorkspaceActionInvocation, dialog_bytes, file_picker_bytes,
    menu_bytes, notification_bytes, palette_bytes, panel_bytes, status_bytes,
    theme_bytes, toolbar_bytes, workspace_action_invocation_bytes,
};

/// Validated, quota-checked surface mutation ready to be committed to
/// [`PluginUiRegistry`] after host sink dispatch succeeds.
#[derive(Debug, Clone)]
pub(crate) struct StagedMutation {
    plugin_id: String,
    surface_kind: SurfaceKind,
    projected_bytes: usize,
    event: UiSurfaceEvent,
}

impl StagedMutation {
    pub(crate) const fn surface_kind(&self) -> SurfaceKind {
        self.surface_kind
    }

    pub(crate) const fn event(&self) -> &UiSurfaceEvent {
        &self.event
    }
}

impl PluginUiRegistry {
    /// Validates, sanitizes, and quota-checks an [`AuthorizedRequest`] without
    /// mutating registry state.
    pub(crate) fn stage_authorized(
        &self,
        authorized: &AuthorizedRequest,
        context: InvocationContext,
    ) -> Result<StagedMutation, UiSurfaceError> {
        let plugin_id = authorized.plugin_id.as_str();
        let request_id = authorized.request_id.as_str();
        require_id("plugin_id", plugin_id)?;
        require_id("request_id", request_id)?;

        // Never trust a caller-supplied `false` on requests that mandate consent.
        let requires_user_consent = authorized.requires_user_consent
            || authorized.request.requires_user_consent();

        match &authorized.request {
            UiRequest::ShowMenu {
                menu_id,
                title,
                items,
            } => self.stage_menu(plugin_id, menu_id, title, items),
            UiRequest::ShowDialog {
                dialog_id,
                title,
                body,
                actions,
                elevated,
            } => self.stage_dialog(
                DialogInput {
                    plugin_id,
                    request_id,
                    dialog_id,
                    title,
                    body,
                    actions,
                    elevated: *elevated,
                    requires_user_consent,
                },
                context,
            ),
            UiRequest::SetToolbarButton {
                button_id,
                label,
                tooltip,
                icon,
            } => self.stage_toolbar_button(
                plugin_id,
                button_id,
                label,
                tooltip.as_deref(),
                icon.as_deref(),
            ),
            UiRequest::RegisterSidebarPanel {
                panel_id,
                title,
                icon,
            } => self.stage_register_sidebar_panel(
                plugin_id,
                panel_id,
                title,
                icon.as_deref(),
            ),
            UiRequest::UpdateSidebarPanel {
                panel_id,
                title,
                body,
            } => self.stage_update_sidebar_panel(
                plugin_id,
                panel_id,
                title.as_deref(),
                body,
            ),
            UiRequest::SetStatusWidget {
                widget_id,
                text,
                tooltip,
            } => self.stage_status_widget(plugin_id, widget_id, text, tooltip.as_deref()),
            UiRequest::RegisterCommandPaletteEntry {
                entry_id,
                title,
                subtitle,
            } => self.stage_command_palette_entry(
                plugin_id,
                entry_id,
                title,
                subtitle.as_deref(),
            ),
            UiRequest::SendNotification {
                title,
                body,
                urgency,
            } => self.stage_notification(
                plugin_id,
                request_id,
                title,
                body,
                *urgency,
                requires_user_consent,
            ),
            UiRequest::OpenFilePicker {
                picker_id,
                title,
                scope,
                multiple,
            } => self.stage_file_picker(
                FilePickerInput {
                    plugin_id,
                    request_id,
                    picker_id,
                    title,
                    scope: *scope,
                    multiple: *multiple,
                },
                context,
            ),
            UiRequest::InvokeWorkspaceAction { action } => {
                self.stage_workspace_action(plugin_id, request_id, action)
            }
            UiRequest::RegisterThemeExtension {
                theme_id,
                name,
                tokens,
            } => self.stage_theme_extension(plugin_id, theme_id, name, tokens),
            other => Err(UiSurfaceError::UnsupportedUiSurface {
                request_kind: other.request_kind(),
            }),
        }
    }

    /// Commits a previously staged mutation into registry storage and updates
    /// tracked plugin byte usage.
    pub(crate) fn commit_staged(&mut self, staged: StagedMutation) -> UiSurfaceEvent {
        self.set_plugin_bytes(&staged.plugin_id, staged.projected_bytes);
        match &staged.event {
            UiSurfaceEvent::MenuShown(menu) => {
                self.menus.insert(menu.id.clone(), menu.clone());
            }
            UiSurfaceEvent::DialogShown(dialog) => {
                self.dialogs.insert(dialog.id.clone(), dialog.clone());
            }
            UiSurfaceEvent::ToolbarButtonSet(button) => {
                self.toolbar_buttons
                    .insert(button.id.clone(), button.clone());
            }
            UiSurfaceEvent::SidebarPanelUpdated(panel) => {
                self.sidebar_panels.insert(panel.id.clone(), panel.clone());
            }
            UiSurfaceEvent::StatusWidgetSet(widget) => {
                self.status_widgets
                    .insert(widget.id.clone(), widget.clone());
            }
            UiSurfaceEvent::CommandPaletteEntrySet(entry) => {
                self.command_palette_entries
                    .insert(entry.id.clone(), entry.clone());
            }
            UiSurfaceEvent::NotificationQueued(notification) => {
                self.notifications
                    .entry(notification.plugin_id.clone())
                    .or_default()
                    .push(notification.clone());
            }
            UiSurfaceEvent::FilePickerOpened(picker) => {
                self.file_pickers.insert(picker.id.clone(), picker.clone());
            }
            UiSurfaceEvent::WorkspaceActionInvoked(invocation) => {
                self.workspace_actions
                    .entry(invocation.plugin_id.clone())
                    .or_default()
                    .push(invocation.clone());
            }
            UiSurfaceEvent::ThemeExtensionRegistered(extension) => {
                self.theme_extensions
                    .insert(extension.id.clone(), extension.clone());
            }
            UiSurfaceEvent::PluginSurfacesRemoved { .. }
            | UiSurfaceEvent::AllSurfacesCleared => {}
        }
        staged.event
    }

    fn stage_menu(
        &self,
        plugin_id: &str,
        menu_id: &str,
        title: &str,
        items: &[MenuItem],
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("menu_id", menu_id)?;
        require_collection_len("items", items.len())?;
        let id = ScopedSurfaceId::new(plugin_id, menu_id);
        let clean_title = require_sanitized_single("title", title)?;
        let mut clean_items = Vec::with_capacity(items.len());
        let mut seen_ids = BTreeSet::new();
        for item in items {
            require_id("item_id", &item.item_id)?;
            if !seen_ids.insert(item.item_id.as_str()) {
                return Err(BridgeError::DuplicateIdentifier { field: "item_id" }.into());
            }
            let label = require_sanitized_single("item.label", &item.label)?;
            let shortcut = sanitize_optional_single(item.shortcut.as_deref());
            clean_items.push(MenuItem {
                item_id: item.item_id.clone(),
                label,
                shortcut,
            });
        }
        let menu = NativeMenu {
            id: id.clone(),
            title: clean_title,
            items: clean_items,
        };
        let old_bytes = self.menus.get(&id).map_or(0, menu_bytes);
        let new_bytes = menu_bytes(&menu);
        if !self.menus.contains_key(&id) {
            self.check_map_quota(&self.menus, plugin_id, SurfaceKind::Menu)?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::Menu,
            projected_bytes,
            event: UiSurfaceEvent::MenuShown(menu),
        })
    }

    fn stage_dialog(
        &self,
        input: DialogInput<'_>,
        context: InvocationContext,
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("dialog_id", input.dialog_id)?;
        require_collection_len("actions", input.actions.len())?;
        if input.actions.is_empty() {
            return Err(BridgeError::EmptyField { field: "actions" }.into());
        }
        if input.elevated && context != InvocationContext::Interactive {
            return Err(UiSurfaceError::InteractiveActionRequired {
                surface: SurfaceKind::Dialog,
                plugin_id: input.plugin_id.to_owned(),
                request_id: input.request_id.to_owned(),
            });
        }
        let id = ScopedSurfaceId::new(input.plugin_id, input.dialog_id);
        let clean_title = require_sanitized_single("title", input.title)?;
        let clean_body = sanitize_ui_multiline(input.body, MAX_BODY_LEN);
        let mut clean_actions = Vec::with_capacity(input.actions.len());
        let mut seen_ids = BTreeSet::new();
        let mut seen_labels = BTreeSet::new();
        for action in input.actions {
            require_id("action_id", &action.action_id)?;
            if !seen_ids.insert(action.action_id.as_str()) {
                return Err(
                    BridgeError::DuplicateIdentifier { field: "action_id" }.into()
                );
            }
            let label = require_sanitized_single("action.label", &action.label)?;
            if !seen_labels.insert(label.clone()) {
                return Err(BridgeError::DuplicateIdentifier {
                    field: "action.label",
                }
                .into());
            }
            clean_actions.push(DialogAction {
                action_id: action.action_id.clone(),
                label,
            });
        }
        let dialog = NativeDialog {
            id: id.clone(),
            title: clean_title,
            body: clean_body,
            actions: clean_actions,
            elevated: input.elevated,
            requires_user_consent: input.requires_user_consent,
        };
        let old_bytes = self.dialogs.get(&id).map_or(0, dialog_bytes);
        let new_bytes = dialog_bytes(&dialog);
        if !self.dialogs.contains_key(&id) {
            self.check_map_quota(&self.dialogs, input.plugin_id, SurfaceKind::Dialog)?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(input.plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: input.plugin_id.to_owned(),
            surface_kind: SurfaceKind::Dialog,
            projected_bytes,
            event: UiSurfaceEvent::DialogShown(dialog),
        })
    }

    fn stage_toolbar_button(
        &self,
        plugin_id: &str,
        button_id: &str,
        label: &str,
        tooltip: Option<&str>,
        icon: Option<&str>,
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("button_id", button_id)?;
        if let Some(icon_id) = icon {
            require_id("icon", icon_id)?;
        }
        let id = ScopedSurfaceId::new(plugin_id, button_id);
        let button = ToolbarButton {
            id: id.clone(),
            label: require_sanitized_single("label", label)?,
            tooltip: sanitize_optional_single(tooltip),
            icon: icon.map(str::to_owned),
        };
        let old_bytes = self.toolbar_buttons.get(&id).map_or(0, toolbar_bytes);
        let new_bytes = toolbar_bytes(&button);
        if !self.toolbar_buttons.contains_key(&id) {
            self.check_map_quota(
                &self.toolbar_buttons,
                plugin_id,
                SurfaceKind::ToolbarButton,
            )?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::ToolbarButton,
            projected_bytes,
            event: UiSurfaceEvent::ToolbarButtonSet(button),
        })
    }

    fn stage_register_sidebar_panel(
        &self,
        plugin_id: &str,
        panel_id: &str,
        title: &str,
        icon: Option<&str>,
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("panel_id", panel_id)?;
        if let Some(icon_id) = icon {
            require_id("icon", icon_id)?;
        }
        let id = ScopedSurfaceId::new(plugin_id, panel_id);
        let existing_body = self
            .sidebar_panels
            .get(&id)
            .map_or_else(String::new, |p| p.body.clone());
        let panel = SidebarPanel {
            id: id.clone(),
            title: require_sanitized_single("title", title)?,
            icon: icon.map(str::to_owned),
            body: existing_body,
        };
        let old_bytes = self.sidebar_panels.get(&id).map_or(0, panel_bytes);
        let new_bytes = panel_bytes(&panel);
        if !self.sidebar_panels.contains_key(&id) {
            self.check_map_quota(
                &self.sidebar_panels,
                plugin_id,
                SurfaceKind::SidebarPanel,
            )?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::SidebarPanel,
            projected_bytes,
            event: UiSurfaceEvent::SidebarPanelUpdated(panel),
        })
    }

    fn stage_update_sidebar_panel(
        &self,
        plugin_id: &str,
        panel_id: &str,
        title: Option<&str>,
        body: &str,
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("panel_id", panel_id)?;
        let id = ScopedSurfaceId::new(plugin_id, panel_id);
        let Some(existing) = self.sidebar_panels.get(&id) else {
            return Err(UiSurfaceError::SurfaceNotFound {
                surface: SurfaceKind::SidebarPanel,
                scoped_id: id,
            });
        };
        let updated_title = match title {
            Some(raw) => require_sanitized_single("title", raw)?,
            None => existing.title.clone(),
        };
        let updated = SidebarPanel {
            id,
            title: updated_title,
            icon: existing.icon.clone(),
            body: sanitize_ui_multiline(body, MAX_BODY_LEN),
        };
        let old_bytes = panel_bytes(existing);
        let new_bytes = panel_bytes(&updated);
        let projected_bytes =
            self.projected_plugin_bytes(plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::SidebarPanel,
            projected_bytes,
            event: UiSurfaceEvent::SidebarPanelUpdated(updated),
        })
    }

    fn stage_status_widget(
        &self,
        plugin_id: &str,
        widget_id: &str,
        text: &str,
        tooltip: Option<&str>,
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("widget_id", widget_id)?;
        let id = ScopedSurfaceId::new(plugin_id, widget_id);
        let widget = StatusWidget {
            id: id.clone(),
            text: require_sanitized_single("text", text)?,
            tooltip: sanitize_optional_single(tooltip),
        };
        let old_bytes = self.status_widgets.get(&id).map_or(0, status_bytes);
        let new_bytes = status_bytes(&widget);
        if !self.status_widgets.contains_key(&id) {
            self.check_map_quota(
                &self.status_widgets,
                plugin_id,
                SurfaceKind::StatusWidget,
            )?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::StatusWidget,
            projected_bytes,
            event: UiSurfaceEvent::StatusWidgetSet(widget),
        })
    }

    fn stage_command_palette_entry(
        &self,
        plugin_id: &str,
        entry_id: &str,
        title: &str,
        subtitle: Option<&str>,
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("entry_id", entry_id)?;
        let id = ScopedSurfaceId::new(plugin_id, entry_id);
        let entry = CommandPaletteEntry {
            id: id.clone(),
            title: require_sanitized_single("title", title)?,
            subtitle: sanitize_optional_single(subtitle),
        };
        let old_bytes = self
            .command_palette_entries
            .get(&id)
            .map_or(0, palette_bytes);
        let new_bytes = palette_bytes(&entry);
        if !self.command_palette_entries.contains_key(&id) {
            self.check_map_quota(
                &self.command_palette_entries,
                plugin_id,
                SurfaceKind::CommandPalette,
            )?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::CommandPalette,
            projected_bytes,
            event: UiSurfaceEvent::CommandPaletteEntrySet(entry),
        })
    }

    fn stage_notification(
        &self,
        plugin_id: &str,
        request_id: &str,
        title: &str,
        body: &str,
        urgency: NotificationUrgency,
        requires_user_consent: bool,
    ) -> Result<StagedMutation, UiSurfaceError> {
        let count = self.notifications.get(plugin_id).map_or(0, Vec::len);
        if count >= self.quotas.max_items_per_surface {
            return Err(UiSurfaceError::QuotaExceeded {
                plugin_id: plugin_id.to_owned(),
                surface: SurfaceKind::Notification,
                count,
                limit: self.quotas.max_items_per_surface,
            });
        }
        let notification = DesktopNotification {
            plugin_id: plugin_id.to_owned(),
            request_id: request_id.to_owned(),
            title: require_sanitized_single("title", title)?,
            body: sanitize_ui_multiline(body, MAX_BODY_LEN),
            urgency,
            requires_user_consent,
        };
        let added_bytes = notification_bytes(&notification);
        let projected_bytes = self.projected_plugin_bytes(plugin_id, 0, added_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::Notification,
            projected_bytes,
            event: UiSurfaceEvent::NotificationQueued(notification),
        })
    }

    fn stage_file_picker(
        &self,
        input: FilePickerInput<'_>,
        context: InvocationContext,
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("picker_id", input.picker_id)?;
        if context != InvocationContext::Interactive {
            return Err(UiSurfaceError::InteractiveActionRequired {
                surface: SurfaceKind::FilePicker,
                plugin_id: input.plugin_id.to_owned(),
                request_id: input.request_id.to_owned(),
            });
        }
        let id = ScopedSurfaceId::new(input.plugin_id, input.picker_id);
        let picker = FilePickerRequest {
            id: id.clone(),
            title: require_sanitized_single("title", input.title)?,
            scope: input.scope,
            multiple: input.multiple,
        };
        let old_bytes = self.file_pickers.get(&id).map_or(0, file_picker_bytes);
        let new_bytes = file_picker_bytes(&picker);
        if !self.file_pickers.contains_key(&id) {
            self.check_map_quota(
                &self.file_pickers,
                input.plugin_id,
                SurfaceKind::FilePicker,
            )?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(input.plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: input.plugin_id.to_owned(),
            surface_kind: SurfaceKind::FilePicker,
            projected_bytes,
            event: UiSurfaceEvent::FilePickerOpened(picker),
        })
    }

    fn stage_workspace_action(
        &self,
        plugin_id: &str,
        request_id: &str,
        action: &WorkspaceActionKind,
    ) -> Result<StagedMutation, UiSurfaceError> {
        match action {
            WorkspaceActionKind::SwitchWorkspace { workspace_id } => {
                require_id("workspace_id", workspace_id)?;
            }
            WorkspaceActionKind::FocusPane { .. } => {}
            WorkspaceActionKind::RunCommand { command_id } => {
                require_id("command_id", command_id)?;
            }
            WorkspaceActionKind::RunUserAction { action_id } => {
                require_id("action_id", action_id)?;
            }
        }
        let count = self.workspace_actions.get(plugin_id).map_or(0, Vec::len);
        if count >= self.quotas.max_items_per_surface {
            return Err(UiSurfaceError::QuotaExceeded {
                plugin_id: plugin_id.to_owned(),
                surface: SurfaceKind::WorkspaceAction,
                count,
                limit: self.quotas.max_items_per_surface,
            });
        }
        let invocation = WorkspaceActionInvocation {
            plugin_id: plugin_id.to_owned(),
            request_id: request_id.to_owned(),
            action: action.clone(),
        };
        let added_bytes = workspace_action_invocation_bytes(&invocation);
        let projected_bytes = self.projected_plugin_bytes(plugin_id, 0, added_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::WorkspaceAction,
            projected_bytes,
            event: UiSurfaceEvent::WorkspaceActionInvoked(invocation),
        })
    }

    fn stage_theme_extension(
        &self,
        plugin_id: &str,
        theme_id: &str,
        name: &str,
        tokens: &[ThemeToken],
    ) -> Result<StagedMutation, UiSurfaceError> {
        require_id("theme_id", theme_id)?;
        require_collection_len("tokens", tokens.len())?;
        let mut seen_keys = BTreeSet::new();
        for token in tokens {
            if !seen_keys.insert(token.key.as_str()) {
                return Err(
                    BridgeError::DuplicateIdentifier { field: "token.key" }.into()
                );
            }
            validate_theme_token(token)?;
        }
        let id = ScopedSurfaceId::new(plugin_id, theme_id);
        let extension = ThemeExtension {
            id: id.clone(),
            name: require_sanitized_single("name", name)?,
            tokens: tokens.to_vec(),
        };
        let old_bytes = self.theme_extensions.get(&id).map_or(0, theme_bytes);
        let new_bytes = theme_bytes(&extension);
        if !self.theme_extensions.contains_key(&id) {
            self.check_map_quota(
                &self.theme_extensions,
                plugin_id,
                SurfaceKind::ThemeExtension,
            )?;
        }
        let projected_bytes =
            self.projected_plugin_bytes(plugin_id, old_bytes, new_bytes)?;
        Ok(StagedMutation {
            plugin_id: plugin_id.to_owned(),
            surface_kind: SurfaceKind::ThemeExtension,
            projected_bytes,
            event: UiSurfaceEvent::ThemeExtensionRegistered(extension),
        })
    }
}

struct DialogInput<'a> {
    plugin_id: &'a str,
    request_id: &'a str,
    dialog_id: &'a str,
    title: &'a str,
    body: &'a str,
    actions: &'a [DialogAction],
    elevated: bool,
    requires_user_consent: bool,
}

struct FilePickerInput<'a> {
    plugin_id: &'a str,
    request_id: &'a str,
    picker_id: &'a str,
    title: &'a str,
    scope: FilePickerScope,
    multiple: bool,
}

fn require_id(field: &'static str, value: &str) -> Result<(), UiSurfaceError> {
    if is_valid_identifier(value) {
        Ok(())
    } else {
        Err(BridgeError::InvalidIdentifier { field }.into())
    }
}

fn require_collection_len(
    field: &'static str,
    count: usize,
) -> Result<(), UiSurfaceError> {
    if count <= MAX_COLLECTION_ITEMS {
        Ok(())
    } else {
        Err(BridgeError::CollectionTooLarge {
            field,
            count,
            limit: MAX_COLLECTION_ITEMS,
        }
        .into())
    }
}

fn require_sanitized_single(
    field: &'static str,
    raw: &str,
) -> Result<String, UiSurfaceError> {
    let clean = sanitize_ui_single_line(raw, MAX_LABEL_LEN);
    if !has_visible_ui_text(&clean) {
        return Err(UiSurfaceError::EmptySanitizedText { field });
    }
    Ok(clean)
}

fn sanitize_optional_single(raw: Option<&str>) -> Option<String> {
    raw.map(|text| sanitize_ui_single_line(text, MAX_LABEL_LEN))
        .filter(|clean| has_visible_ui_text(clean))
}
