//! Wire envelope and native UI request types for `ourio.ui.v1`.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::negotiation::is_ourio_namespace;
use crate::permissions::PermissionType;
use crate::policy::BridgeError;
use crate::sanitize::{
    MAX_BODY_LEN, MAX_COLLECTION_ITEMS, MAX_LABEL_LEN, has_visible_text,
    is_safe_pane_stdin, is_sensitive_env_var, is_valid_env_var_name, is_valid_identifier,
    is_valid_web_url, sanitize_multiline, sanitize_single_line,
};

/// Maximum serialized envelope size (64 KiB, in bytes), enforced before JSON parsing.
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;

/// Maximum number of pane scrollback lines permitted in [`UiRequest::ReadPaneSnapshot`].
pub const MAX_PANE_SNAPSHOT_LINES: u16 = 1000;

/// Maximum UTF-8 byte length permitted in [`UiRequest::WritePaneStdin`].
const MAX_STDIN_BYTES: usize = MAX_BODY_LEN;

/// Raw frame received from a `zellij pipe` message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipeFrame {
    /// Pipe name (for example `"ourio.ui.v1"` or a legacy plugin pipe name).
    pub pipe_name: String,
    /// Raw payload bytes carried by the pipe.
    pub payload: Vec<u8>,
}

/// Strict versioned envelope carried in `ourio.ui.v1` pipe frames.
///
/// Unknown fields are denied so plugins cannot smuggle self-asserted permissions
/// or unrecognized metadata into the host gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BridgeEnvelope {
    /// Wire protocol version string (must match `"ourio.ui.v1"`).
    pub protocol: String,
    /// Plugin identifier claimed by the sender (verified against host sender ID).
    pub plugin_id: String,
    /// Caller-assigned correlation identifier for this request.
    pub request_id: String,
    /// Typed native UI or capability request payload.
    pub payload: UiRequest,
}

/// Single entry inside a native context or action menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuItem {
    /// Stable menu item identifier.
    pub item_id: String,
    /// Display label shown to the user.
    pub label: String,
    /// Optional keyboard shortcut hint.
    pub shortcut: Option<String>,
}

/// Action button rendered inside a native dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialogAction {
    /// Stable action identifier.
    pub action_id: String,
    /// Display label on the dialog button.
    pub label: String,
}

/// Desktop notification urgency level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationUrgency {
    /// Low-priority background notification.
    Low,
    /// Standard notification.
    Normal,
    /// High-priority notification requiring immediate attention (requires user consent).
    Critical,
}

/// Filesystem scope for a native file picker dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilePickerScope {
    /// Scoped to the active workspace (`OpenFiles`).
    Workspace,
    /// Unrestricted host filesystem (`OpenFiles` + `FullHdAccess`).
    FullFilesystem,
}

/// Workspace-level actions invocable through the bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action_kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceActionKind {
    /// Switch active workspace (`ChangeApplicationState`).
    SwitchWorkspace {
        /// Target workspace identifier.
        workspace_id: String,
    },
    /// Focus a specific pane (`ChangeApplicationState`).
    FocusPane {
        /// Target pane identifier.
        pane_id: u32,
    },
    /// Run a registered command (`ChangeApplicationState` + `RunCommands`).
    RunCommand {
        /// Registered command identifier.
        command_id: String,
    },
    /// Run a user-scoped action (`ChangeApplicationState` + `RunActionsAsUser`).
    RunUserAction {
        /// Registered user action identifier.
        action_id: String,
    },
}

/// Single key-value color or style token for a theme extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeToken {
    /// Token key (for example `"bg.primary"`).
    pub key: String,
    /// Token value (for example `"#0b0f19"`).
    pub value: String,
}

/// HTTP method for plugin web access requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebMethod {
    /// HTTP GET.
    Get,
    /// HTTP POST.
    Post,
}

/// Native Ourio UI extension and Zellij capability request surface for `ourio.ui.v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiRequest {
    /// Show a native menu.
    ShowMenu {
        /// Stable menu identifier.
        menu_id: String,
        /// Menu title.
        title: String,
        /// Menu entries.
        items: Vec<MenuItem>,
    },
    /// Show a native dialog (unconditionally requires explicit user consent).
    ShowDialog {
        /// Stable dialog identifier.
        dialog_id: String,
        /// Dialog title.
        title: String,
        /// Dialog body text.
        body: String,
        /// Dialog action buttons.
        actions: Vec<DialogAction>,
        /// Advisory flag indicating elevated presentation (consent is always required).
        elevated: bool,
    },
    /// Register or update a native toolbar button.
    SetToolbarButton {
        /// Stable toolbar button identifier.
        button_id: String,
        /// Button label.
        label: String,
        /// Optional hover tooltip.
        tooltip: Option<String>,
        /// Optional icon token (validated identifier).
        icon: Option<String>,
    },
    /// Register a custom native sidebar panel.
    RegisterSidebarPanel {
        /// Stable panel identifier.
        panel_id: String,
        /// Panel title.
        title: String,
        /// Optional icon token (validated identifier).
        icon: Option<String>,
    },
    /// Update content of an existing custom sidebar panel.
    UpdateSidebarPanel {
        /// Stable panel identifier.
        panel_id: String,
        /// Optional updated title.
        title: Option<String>,
        /// Panel body content.
        body: String,
    },
    /// Set or update a native status bar widget.
    SetStatusWidget {
        /// Stable widget identifier.
        widget_id: String,
        /// Short status text.
        text: String,
        /// Optional hover tooltip.
        tooltip: Option<String>,
    },
    /// Register an entry in the native command palette.
    RegisterCommandPaletteEntry {
        /// Stable entry identifier.
        entry_id: String,
        /// Entry title.
        title: String,
        /// Optional subtitle.
        subtitle: Option<String>,
    },
    /// Emit a desktop notification (`Critical` urgency requires user consent).
    SendNotification {
        /// Notification title.
        title: String,
        /// Notification body.
        body: String,
        /// Urgency level.
        urgency: NotificationUrgency,
    },
    /// Open a native file picker dialog (requires user consent).
    OpenFilePicker {
        /// Stable picker identifier.
        picker_id: String,
        /// Picker dialog title.
        title: String,
        /// Workspace vs full-filesystem scope.
        scope: FilePickerScope,
        /// Whether multiple selection is enabled.
        multiple: bool,
    },
    /// Write text to the system clipboard (requires user consent).
    WriteClipboard {
        /// Clipboard text payload.
        text: String,
    },
    /// Invoke a workspace action.
    InvokeWorkspaceAction {
        /// Typed workspace action to execute.
        action: WorkspaceActionKind,
    },
    /// Register a native theme extension.
    RegisterThemeExtension {
        /// Stable theme extension identifier.
        theme_id: String,
        /// Display name of the theme extension.
        name: String,
        /// Theme tokens.
        tokens: Vec<ThemeToken>,
    },
    /// Request opening a new terminal pane or plugin.
    OpenTerminalOrPlugin {
        /// Target terminal profile or plugin identifier.
        target_id: String,
        /// Display title for the new pane/plugin.
        title: String,
    },
    /// Write safe printable/newline/tab UTF-8 input bytes to a pane's stdin stream.
    WritePaneStdin {
        /// Target pane identifier.
        pane_id: u32,
        /// UTF-8 data to write to stdin (bounded in bytes; control escapes rejected).
        data: String,
    },
    /// Perform an outbound HTTP/HTTPS web request.
    OpenWebRequest {
        /// Target URL (`http://` or `https://`).
        url: String,
        /// HTTP method.
        method: WebMethod,
    },
    /// Subscribe to CLI pipe events on a named channel.
    SubscribePipeEvents {
        /// Channel identifier.
        channel: String,
    },
    /// Dispatch a message to another plugin.
    DispatchPluginMessage {
        /// Destination plugin identifier.
        target_plugin_id: String,
        /// Channel name.
        channel: String,
        /// Message body.
        message: String,
    },
    /// Expose a local web-backed panel (requires user consent).
    ExposeLocalWebPanel {
        /// Stable panel identifier.
        panel_id: String,
        /// Panel title.
        title: String,
    },
    /// Register an input interceptor layer (requires user consent).
    RegisterInputInterceptor {
        /// Stable interceptor identifier.
        interceptor_id: String,
        /// Display label shown to the user.
        label: String,
    },
    /// Read a bounded snapshot of pane contents (`1..=MAX_PANE_SNAPSHOT_LINES`).
    ReadPaneSnapshot {
        /// Target pane identifier.
        pane_id: u32,
        /// Maximum number of lines requested (`1..=1000`).
        max_lines: u16,
    },
    /// Read named session environment variables (sensitive names denied).
    ReadSessionEnv {
        /// Environment variable names requested.
        variable_names: Vec<String>,
    },
}

const REQ_READ_APP_STATE: &[PermissionType] = &[PermissionType::ReadApplicationState];
const REQ_CHANGE_APP_STATE: &[PermissionType] = &[PermissionType::ChangeApplicationState];
const REQ_OPEN_FILES: &[PermissionType] = &[PermissionType::OpenFiles];
const REQ_FULL_HD_PICKER: &[PermissionType] =
    &[PermissionType::OpenFiles, PermissionType::FullHdAccess];
const REQ_RUN_COMMAND: &[PermissionType] = &[
    PermissionType::ChangeApplicationState,
    PermissionType::RunCommands,
];
const REQ_RUN_USER_ACTION: &[PermissionType] = &[
    PermissionType::ChangeApplicationState,
    PermissionType::RunActionsAsUser,
];
const REQ_WRITE_CLIPBOARD: &[PermissionType] = &[PermissionType::WriteToClipboard];
const REQ_RECONFIGURE: &[PermissionType] = &[PermissionType::Reconfigure];
const REQ_OPEN_TERMINAL_OR_PLUGIN: &[PermissionType] =
    &[PermissionType::OpenTerminalsOrPlugins];
const REQ_WRITE_STDIN: &[PermissionType] = &[PermissionType::WriteToStdin];
const REQ_WEB_ACCESS: &[PermissionType] = &[PermissionType::WebAccess];
const REQ_READ_CLI_PIPES: &[PermissionType] = &[PermissionType::ReadCliPipes];
const REQ_MESSAGE_OTHER_PLUGINS: &[PermissionType] =
    &[PermissionType::MessageAndLaunchOtherPlugins];
const REQ_START_WEB_SERVER: &[PermissionType] = &[PermissionType::StartWebServer];
const REQ_INTERCEPT_INPUT: &[PermissionType] = &[PermissionType::InterceptInput];
const REQ_READ_PANE_CONTENTS: &[PermissionType] = &[PermissionType::ReadPaneContents];
const REQ_READ_SESSION_ENV: &[PermissionType] =
    &[PermissionType::ReadSessionEnvironmentVariables];

impl UiRequest {
    /// Returns a static snake_case tag identifying the request kind for audit logs.
    #[must_use]
    pub const fn request_kind(&self) -> &'static str {
        match self {
            Self::ShowMenu { .. } => "show_menu",
            Self::ShowDialog { .. } => "show_dialog",
            Self::SetToolbarButton { .. } => "set_toolbar_button",
            Self::RegisterSidebarPanel { .. } => "register_sidebar_panel",
            Self::UpdateSidebarPanel { .. } => "update_sidebar_panel",
            Self::SetStatusWidget { .. } => "set_status_widget",
            Self::RegisterCommandPaletteEntry { .. } => "register_command_palette_entry",
            Self::SendNotification { .. } => "send_notification",
            Self::OpenFilePicker { .. } => "open_file_picker",
            Self::WriteClipboard { .. } => "write_clipboard",
            Self::InvokeWorkspaceAction { .. } => "invoke_workspace_action",
            Self::RegisterThemeExtension { .. } => "register_theme_extension",
            Self::OpenTerminalOrPlugin { .. } => "open_terminal_or_plugin",
            Self::WritePaneStdin { .. } => "write_pane_stdin",
            Self::OpenWebRequest { .. } => "open_web_request",
            Self::SubscribePipeEvents { .. } => "subscribe_pipe_events",
            Self::DispatchPluginMessage { .. } => "dispatch_plugin_message",
            Self::ExposeLocalWebPanel { .. } => "expose_local_web_panel",
            Self::RegisterInputInterceptor { .. } => "register_input_interceptor",
            Self::ReadPaneSnapshot { .. } => "read_pane_snapshot",
            Self::ReadSessionEnv { .. } => "read_session_env",
        }
    }

    /// Returns the plugin-local surface identifier for requests that target or
    /// register a named UI surface, or `None` for non-surface requests.
    #[must_use]
    pub fn local_surface_id(&self) -> Option<&str> {
        match self {
            Self::ShowMenu { menu_id, .. } => Some(menu_id),
            Self::ShowDialog { dialog_id, .. } => Some(dialog_id),
            Self::SetToolbarButton { button_id, .. } => Some(button_id),
            Self::RegisterSidebarPanel { panel_id, .. }
            | Self::UpdateSidebarPanel { panel_id, .. }
            | Self::ExposeLocalWebPanel { panel_id, .. } => Some(panel_id),
            Self::SetStatusWidget { widget_id, .. } => Some(widget_id),
            Self::RegisterCommandPaletteEntry { entry_id, .. } => Some(entry_id),
            Self::OpenFilePicker { picker_id, .. } => Some(picker_id),
            Self::RegisterThemeExtension { theme_id, .. } => Some(theme_id),
            Self::RegisterInputInterceptor { interceptor_id, .. } => Some(interceptor_id),
            Self::SendNotification { .. }
            | Self::WriteClipboard { .. }
            | Self::InvokeWorkspaceAction { .. }
            | Self::OpenTerminalOrPlugin { .. }
            | Self::WritePaneStdin { .. }
            | Self::OpenWebRequest { .. }
            | Self::SubscribePipeEvents { .. }
            | Self::DispatchPluginMessage { .. }
            | Self::ReadPaneSnapshot { .. }
            | Self::ReadSessionEnv { .. } => None,
        }
    }

    /// Returns the exact Zellij [`PermissionType`]s strictly required for this request.
    #[must_use]
    pub const fn required_permissions(&self) -> &'static [PermissionType] {
        match self {
            Self::ShowMenu { .. }
            | Self::ShowDialog { .. }
            | Self::SetToolbarButton { .. }
            | Self::RegisterSidebarPanel { .. }
            | Self::UpdateSidebarPanel { .. }
            | Self::SetStatusWidget { .. }
            | Self::RegisterCommandPaletteEntry { .. }
            | Self::SendNotification { .. } => REQ_READ_APP_STATE,
            Self::OpenFilePicker {
                scope: FilePickerScope::Workspace,
                ..
            } => REQ_OPEN_FILES,
            Self::OpenFilePicker {
                scope: FilePickerScope::FullFilesystem,
                ..
            } => REQ_FULL_HD_PICKER,
            Self::WriteClipboard { .. } => REQ_WRITE_CLIPBOARD,
            Self::InvokeWorkspaceAction { action } => match action {
                WorkspaceActionKind::SwitchWorkspace { .. }
                | WorkspaceActionKind::FocusPane { .. } => REQ_CHANGE_APP_STATE,
                WorkspaceActionKind::RunCommand { .. } => REQ_RUN_COMMAND,
                WorkspaceActionKind::RunUserAction { .. } => REQ_RUN_USER_ACTION,
            },
            Self::RegisterThemeExtension { .. } => REQ_RECONFIGURE,
            Self::OpenTerminalOrPlugin { .. } => REQ_OPEN_TERMINAL_OR_PLUGIN,
            Self::WritePaneStdin { .. } => REQ_WRITE_STDIN,
            Self::OpenWebRequest { .. } => REQ_WEB_ACCESS,
            Self::SubscribePipeEvents { .. } => REQ_READ_CLI_PIPES,
            Self::DispatchPluginMessage { .. } => REQ_MESSAGE_OTHER_PLUGINS,
            Self::ExposeLocalWebPanel { .. } => REQ_START_WEB_SERVER,
            Self::RegisterInputInterceptor { .. } => REQ_INTERCEPT_INPUT,
            Self::ReadPaneSnapshot { .. } => REQ_READ_PANE_CONTENTS,
            Self::ReadSessionEnv { .. } => REQ_READ_SESSION_ENV,
        }
    }

    /// Returns `true` when the request requires explicit interactive user consent
    /// in addition to Zellij permission grants (`OD-7`).
    #[must_use]
    pub const fn requires_user_consent(&self) -> bool {
        matches!(
            self,
            Self::ShowDialog { .. }
                | Self::OpenFilePicker { .. }
                | Self::ExposeLocalWebPanel { .. }
                | Self::RegisterInputInterceptor { .. }
                | Self::WriteClipboard { .. }
                | Self::SendNotification {
                    urgency: NotificationUrgency::Critical,
                    ..
                }
        )
    }

    /// Validates identifiers/collections and sanitizes all UI display strings in place.
    pub(crate) fn validate_and_sanitize(&mut self) -> Result<(), BridgeError> {
        match self {
            Self::ShowMenu {
                menu_id,
                title,
                items,
            } => {
                require_id("menu_id", menu_id)?;
                require_collection_len("items", items.len())?;
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
                let mut seen = BTreeSet::new();
                for item in items {
                    require_id("item_id", &item.item_id)?;
                    if !seen.insert(item.item_id.as_str()) {
                        return Err(BridgeError::DuplicateIdentifier {
                            field: "item_id",
                        });
                    }
                    item.label = sanitize_single_line(&item.label, MAX_LABEL_LEN);
                    require_non_empty_text("item.label", &item.label)?;
                    item.shortcut = sanitize_optional_hint(item.shortcut.as_deref());
                }
            }
            Self::ShowDialog {
                dialog_id,
                title,
                body,
                actions,
                ..
            } => {
                require_id("dialog_id", dialog_id)?;
                require_collection_len("actions", actions.len())?;
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
                if actions.is_empty() {
                    return Err(BridgeError::EmptyField { field: "actions" });
                }
                *body = sanitize_multiline(body, MAX_BODY_LEN);
                let mut seen_ids = BTreeSet::new();
                let mut seen_labels = BTreeSet::new();
                for action in actions {
                    require_id("action_id", &action.action_id)?;
                    if !seen_ids.insert(action.action_id.as_str()) {
                        return Err(BridgeError::DuplicateIdentifier {
                            field: "action_id",
                        });
                    }
                    action.label = sanitize_single_line(&action.label, MAX_LABEL_LEN);
                    require_non_empty_text("action.label", &action.label)?;
                    if !seen_labels.insert(action.label.as_str()) {
                        return Err(BridgeError::DuplicateIdentifier {
                            field: "action.label",
                        });
                    }
                }
            }
            Self::SetToolbarButton {
                button_id,
                label,
                tooltip,
                icon,
            } => {
                require_id("button_id", button_id)?;
                *label = sanitize_single_line(label, MAX_LABEL_LEN);
                require_non_empty_text("label", label)?;
                *tooltip = sanitize_optional_hint(tooltip.as_deref());
                if let Some(icon_id) = icon.as_deref() {
                    require_id("icon", icon_id)?;
                }
            }
            Self::RegisterSidebarPanel {
                panel_id,
                title,
                icon,
            } => {
                require_id("panel_id", panel_id)?;
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
                if let Some(icon_id) = icon.as_deref() {
                    require_id("icon", icon_id)?;
                }
            }
            Self::UpdateSidebarPanel {
                panel_id,
                title,
                body,
            } => {
                require_id("panel_id", panel_id)?;
                if let Some(updated_title) = title.as_mut() {
                    *updated_title = sanitize_single_line(updated_title, MAX_LABEL_LEN);
                    require_non_empty_text("title", updated_title)?;
                }
                *body = sanitize_multiline(body, MAX_BODY_LEN);
            }
            Self::SetStatusWidget {
                widget_id,
                text,
                tooltip,
            } => {
                require_id("widget_id", widget_id)?;
                *text = sanitize_single_line(text, MAX_LABEL_LEN);
                require_non_empty_text("text", text)?;
                *tooltip = sanitize_optional_hint(tooltip.as_deref());
            }
            Self::RegisterCommandPaletteEntry {
                entry_id,
                title,
                subtitle,
            } => {
                require_id("entry_id", entry_id)?;
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
                *subtitle = sanitize_optional_hint(subtitle.as_deref());
            }
            Self::SendNotification { title, body, .. } => {
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
                *body = sanitize_multiline(body, MAX_BODY_LEN);
            }
            Self::OpenFilePicker {
                picker_id, title, ..
            } => {
                require_id("picker_id", picker_id)?;
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
            }
            Self::WriteClipboard { text } => {
                *text = sanitize_multiline(text, MAX_BODY_LEN);
            }
            Self::InvokeWorkspaceAction { action } => match action {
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
            },
            Self::RegisterThemeExtension {
                theme_id,
                name,
                tokens,
            } => {
                require_id("theme_id", theme_id)?;
                require_collection_len("tokens", tokens.len())?;
                *name = sanitize_single_line(name, MAX_LABEL_LEN);
                require_non_empty_text("name", name)?;
                let mut seen = BTreeSet::new();
                for token in tokens {
                    require_id("token.key", &token.key)?;
                    if !seen.insert(token.key.as_str()) {
                        return Err(BridgeError::DuplicateIdentifier {
                            field: "token.key",
                        });
                    }
                    token.value = sanitize_single_line(&token.value, MAX_LABEL_LEN);
                }
            }
            Self::OpenTerminalOrPlugin { target_id, title } => {
                require_id("target_id", target_id)?;
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
            }
            Self::WritePaneStdin { data, .. } => {
                if data.len() > MAX_STDIN_BYTES {
                    return Err(BridgeError::PayloadTooLarge {
                        size: data.len(),
                        limit: MAX_STDIN_BYTES,
                    });
                }
                if !is_safe_pane_stdin(data) {
                    return Err(BridgeError::InvalidPayload {
                        field: "data",
                        reason: "forbidden control sequence in pane stdin",
                    });
                }
            }
            Self::OpenWebRequest { url, .. } => {
                if !is_valid_web_url(url) {
                    return Err(BridgeError::InvalidIdentifier { field: "url" });
                }
            }
            Self::SubscribePipeEvents { channel } => {
                require_id("channel", channel)?;
                if is_ourio_namespace(channel) {
                    return Err(BridgeError::InvalidPayload {
                        field: "channel",
                        reason: "reserved ourio.ui channel namespace",
                    });
                }
            }
            Self::DispatchPluginMessage {
                target_plugin_id,
                channel,
                message,
            } => {
                require_id("target_plugin_id", target_plugin_id)?;
                require_id("channel", channel)?;
                if is_ourio_namespace(channel) {
                    return Err(BridgeError::InvalidPayload {
                        field: "channel",
                        reason: "reserved ourio.ui channel namespace",
                    });
                }
                *message = sanitize_multiline(message, MAX_BODY_LEN);
            }
            Self::ExposeLocalWebPanel { panel_id, title } => {
                require_id("panel_id", panel_id)?;
                *title = sanitize_single_line(title, MAX_LABEL_LEN);
                require_non_empty_text("title", title)?;
            }
            Self::RegisterInputInterceptor {
                interceptor_id,
                label,
            } => {
                require_id("interceptor_id", interceptor_id)?;
                *label = sanitize_single_line(label, MAX_LABEL_LEN);
                require_non_empty_text("label", label)?;
            }
            Self::ReadPaneSnapshot { max_lines, .. } => {
                if *max_lines == 0 || *max_lines > MAX_PANE_SNAPSHOT_LINES {
                    return Err(BridgeError::InvalidPayload {
                        field: "max_lines",
                        reason: "max_lines must be within 1..=1000",
                    });
                }
            }
            Self::ReadSessionEnv { variable_names } => {
                require_collection_len("variable_names", variable_names.len())?;
                for var in variable_names {
                    if !is_valid_env_var_name(var) {
                        return Err(BridgeError::InvalidIdentifier {
                            field: "variable_name",
                        });
                    }
                    if is_sensitive_env_var(var) {
                        return Err(BridgeError::InvalidPayload {
                            field: "variable_names",
                            reason: "sensitive environment variable denied",
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

fn require_id(field: &'static str, value: &str) -> Result<(), BridgeError> {
    if is_valid_identifier(value) {
        Ok(())
    } else {
        Err(BridgeError::InvalidIdentifier { field })
    }
}

fn require_non_empty_text(field: &'static str, value: &str) -> Result<(), BridgeError> {
    if has_visible_text(value) {
        Ok(())
    } else {
        Err(BridgeError::EmptyField { field })
    }
}

fn sanitize_optional_hint(value: Option<&str>) -> Option<String> {
    value
        .map(|text| sanitize_single_line(text, MAX_LABEL_LEN))
        .filter(|sanitized| has_visible_text(sanitized))
}

fn require_collection_len(field: &'static str, count: usize) -> Result<(), BridgeError> {
    if count <= MAX_COLLECTION_ITEMS {
        Ok(())
    } else {
        Err(BridgeError::CollectionTooLarge {
            field,
            count,
            limit: MAX_COLLECTION_ITEMS,
        })
    }
}
