//! MCP tool descriptors, JSON schemas, and strict argument validation.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::backend::{McpBackend, SplitDirection};
use crate::capabilities::{McpCapabilities, ToolCapability};
use crate::error::McpError;
use crate::protocol::zeroize_json_value;

/// Maximum byte length of an identifier or title argument.
pub const MAX_IDENTIFIER_BYTES: usize = 256;

/// Maximum byte length of a `send_input` payload.
pub const MAX_SEND_INPUT_BYTES: usize = 16_384;

/// Maximum byte length of a `run_command` payload.
pub const MAX_RUN_COMMAND_BYTES: usize = 4_096;

/// All supported MCP tool names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolName {
    Status,
    ListWindows,
    ListWorkspaces,
    ListSessions,
    ListTabs,
    ListPanes,
    OpenWorkspace,
    SwitchWorkspace,
    NewTab,
    SplitPane,
    FocusPane,
    SendInput,
    RunCommand,
}

impl ToolName {
    pub(crate) const ALL: [Self; 13] = [
        Self::Status,
        Self::ListWindows,
        Self::ListWorkspaces,
        Self::ListSessions,
        Self::ListTabs,
        Self::ListPanes,
        Self::OpenWorkspace,
        Self::SwitchWorkspace,
        Self::NewTab,
        Self::SplitPane,
        Self::FocusPane,
        Self::SendInput,
        Self::RunCommand,
    ];

    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "ourio_status" => Some(Self::Status),
            "ourio_list_windows" => Some(Self::ListWindows),
            "ourio_list_workspaces" => Some(Self::ListWorkspaces),
            "ourio_list_sessions" => Some(Self::ListSessions),
            "ourio_list_tabs" => Some(Self::ListTabs),
            "ourio_list_panes" => Some(Self::ListPanes),
            "ourio_open_workspace" => Some(Self::OpenWorkspace),
            "ourio_switch_workspace" => Some(Self::SwitchWorkspace),
            "ourio_new_tab" => Some(Self::NewTab),
            "ourio_split_pane" => Some(Self::SplitPane),
            "ourio_focus_pane" => Some(Self::FocusPane),
            "ourio_send_input" => Some(Self::SendInput),
            "ourio_run_command" => Some(Self::RunCommand),
            _ => None,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "ourio_status",
            Self::ListWindows => "ourio_list_windows",
            Self::ListWorkspaces => "ourio_list_workspaces",
            Self::ListSessions => "ourio_list_sessions",
            Self::ListTabs => "ourio_list_tabs",
            Self::ListPanes => "ourio_list_panes",
            Self::OpenWorkspace => "ourio_open_workspace",
            Self::SwitchWorkspace => "ourio_switch_workspace",
            Self::NewTab => "ourio_new_tab",
            Self::SplitPane => "ourio_split_pane",
            Self::FocusPane => "ourio_focus_pane",
            Self::SendInput => "ourio_send_input",
            Self::RunCommand => "ourio_run_command",
        }
    }

    pub(crate) const fn required_capability(self) -> ToolCapability {
        match self {
            Self::Status
            | Self::ListWindows
            | Self::ListWorkspaces
            | Self::ListSessions
            | Self::ListTabs
            | Self::ListPanes => ToolCapability::Observe,
            Self::OpenWorkspace
            | Self::SwitchWorkspace
            | Self::NewTab
            | Self::SplitPane
            | Self::FocusPane => ToolCapability::Control,
            Self::SendInput => ToolCapability::SendInput,
            Self::RunCommand => ToolCapability::RunCommand,
        }
    }

    pub(crate) const fn requires_extended_layout(self) -> bool {
        matches!(self, Self::OpenWorkspace | Self::NewTab | Self::SplitPane)
    }

    pub(crate) const fn description(self) -> &'static str {
        match self {
            Self::Status => "Return Ourio automation server status and layout counts.",
            Self::ListWindows => "List all open Ourio windows.",
            Self::ListWorkspaces => "List all Ourio workspaces.",
            Self::ListSessions => "List all Ourio multiplexer sessions.",
            Self::ListTabs => "List all Ourio tabs.",
            Self::ListPanes => "List all Ourio terminal panes.",
            Self::OpenWorkspace => "Open or create a new Ourio workspace (requires control).",
            Self::SwitchWorkspace => "Switch focus to an existing workspace (requires control).",
            Self::NewTab => "Open a new tab inside a session (requires control).",
            Self::SplitPane => "Split an existing terminal pane (requires control).",
            Self::FocusPane => "Focus an existing terminal pane (requires control).",
            Self::SendInput => "Send raw input text to a pane (requires send_input).",
            Self::RunCommand => "Execute a single-line command in a pane (requires run_command).",
        }
    }

    pub(crate) fn input_schema(self) -> Value {
        match self {
            Self::Status
            | Self::ListWindows
            | Self::ListWorkspaces
            | Self::ListSessions
            | Self::ListTabs
            | Self::ListPanes => empty_object_schema(),
            Self::OpenWorkspace => json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES },
                    "window_id": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
            Self::SwitchWorkspace => json!({
                "type": "object",
                "properties": {
                    "workspace_id": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES }
                },
                "required": ["workspace_id"],
                "additionalProperties": false
            }),
            Self::NewTab => json!({
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES },
                    "title": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES }
                },
                "required": ["session_id"],
                "additionalProperties": false
            }),
            Self::SplitPane => json!({
                "type": "object",
                "properties": {
                    "pane_id": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES },
                    "direction": { "type": "string", "enum": ["horizontal", "vertical"] }
                },
                "required": ["pane_id", "direction"],
                "additionalProperties": false
            }),
            Self::FocusPane => json!({
                "type": "object",
                "properties": {
                    "pane_id": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES }
                },
                "required": ["pane_id"],
                "additionalProperties": false
            }),
            Self::SendInput => json!({
                "type": "object",
                "properties": {
                    "pane_id": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES },
                    "data": { "type": "string", "minLength": 1, "maxLength": MAX_SEND_INPUT_BYTES }
                },
                "required": ["pane_id", "data"],
                "additionalProperties": false
            }),
            Self::RunCommand => json!({
                "type": "object",
                "properties": {
                    "pane_id": { "type": "string", "minLength": 1, "maxLength": MAX_IDENTIFIER_BYTES },
                    "command": { "type": "string", "minLength": 1, "maxLength": MAX_RUN_COMMAND_BYTES }
                },
                "required": ["pane_id", "command"],
                "additionalProperties": false
            }),
        }
    }

    pub(crate) fn descriptor(self) -> ToolDescriptor {
        ToolDescriptor {
            name: self.as_str(),
            description: self.description(),
            input_schema: self.input_schema(),
        }
    }
}

/// MCP `tools/list` tool descriptor entry.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolDescriptor {
    name: &'static str,
    description: &'static str,
    input_schema: Value,
}

/// Returns descriptors for all tools permitted by `capabilities` and supported by the backend.
pub(crate) fn list_permitted_tools(
    capabilities: McpCapabilities,
    supports_extended_layout: bool,
) -> Vec<ToolDescriptor> {
    ToolName::ALL
        .into_iter()
        .filter(|tool| {
            capabilities.allows(tool.required_capability())
                && (!tool.requires_extended_layout() || supports_extended_layout)
        })
        .map(ToolName::descriptor)
        .collect()
}

fn empty_object_schema() -> Value {
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

fn deserialize_zeroizing<'de, D>(deserializer: D) -> Result<Zeroizing<String>, D::Error>
where
    D: Deserializer<'de>,
{
    String::deserialize(deserializer).map(Zeroizing::new)
}

fn validate_identifier(field: &str, value: &str) -> Result<(), McpError> {
    if value.is_empty() {
        return Err(McpError::InvalidArguments(format!(
            "{field} must not be empty"
        )));
    }
    if value.len() > MAX_IDENTIFIER_BYTES {
        return Err(McpError::InvalidArguments(format!(
            "{field} exceeds maximum length of {MAX_IDENTIFIER_BYTES} bytes"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(McpError::InvalidArguments(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenWorkspaceArgs {
    name: String,
    #[serde(default)]
    window_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchWorkspaceArgs {
    workspace_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewTabArgs {
    session_id: String,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitPaneArgs {
    pane_id: String,
    direction: SplitDirection,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FocusPaneArgs {
    pane_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendInputArgs {
    pane_id: String,
    #[serde(deserialize_with = "deserialize_zeroizing")]
    data: Zeroizing<String>,
}

impl fmt::Debug for SendInputArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendInputArgs")
            .field("pane_id", &self.pane_id)
            .field("data", &"[REDACTED]")
            .finish()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunCommandArgs {
    pane_id: String,
    #[serde(deserialize_with = "deserialize_zeroizing")]
    command: Zeroizing<String>,
}

impl fmt::Debug for RunCommandArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunCommandArgs")
            .field("pane_id", &self.pane_id)
            .field("command", &"[REDACTED]")
            .finish()
    }
}

fn parse_args<T: for<'de> Deserialize<'de>>(mut arguments: Value) -> Result<T, McpError> {
    if !arguments.is_object() {
        zeroize_json_value(&mut arguments);
        return Err(McpError::InvalidArguments(
            "tool arguments must be a JSON object".to_owned(),
        ));
    }
    let parsed = T::deserialize(&arguments);
    zeroize_json_value(&mut arguments);
    parsed.map_err(|_| {
        McpError::InvalidArguments("tool arguments failed schema validation".to_owned())
    })
}

fn serialize_result<T: Serialize>(value: &T) -> Result<String, McpError> {
    serde_json::to_string(value)
        .map_err(|err| McpError::Backend(format!("failed to serialize tool result: {err}")))
}

/// Validates `arguments` against `tool`'s strict schema and executes it against `backend`.
///
/// Returns the serialized JSON text payload for the MCP `CallToolResult`.
pub(crate) fn dispatch_tool<B: McpBackend>(
    backend: &B,
    capabilities: McpCapabilities,
    tool: ToolName,
    mut arguments: Value,
) -> Result<String, McpError> {
    if tool.requires_extended_layout() && !backend.supports_extended_layout() {
        zeroize_json_value(&mut arguments);
        return Err(McpError::UnsupportedOperation(format!(
            "{} is not supported by the active backend",
            tool.as_str()
        )));
    }

    match tool {
        ToolName::Status => {
            let _: EmptyArgs = parse_args(arguments)?;
            let status = backend.status(capabilities.any_control_enabled())?;
            serialize_result(&status)
        }
        ToolName::ListWindows => {
            let _: EmptyArgs = parse_args(arguments)?;
            let windows = backend.list_windows()?;
            serialize_result(&windows)
        }
        ToolName::ListWorkspaces => {
            let _: EmptyArgs = parse_args(arguments)?;
            let workspaces = backend.list_workspaces()?;
            serialize_result(&workspaces)
        }
        ToolName::ListSessions => {
            let _: EmptyArgs = parse_args(arguments)?;
            let sessions = backend.list_sessions()?;
            serialize_result(&sessions)
        }
        ToolName::ListTabs => {
            let _: EmptyArgs = parse_args(arguments)?;
            let tabs = backend.list_tabs()?;
            serialize_result(&tabs)
        }
        ToolName::ListPanes => {
            let _: EmptyArgs = parse_args(arguments)?;
            let panes = backend.list_panes()?;
            serialize_result(&panes)
        }
        ToolName::OpenWorkspace => {
            let args: OpenWorkspaceArgs = parse_args(arguments)?;
            validate_identifier("name", &args.name)?;
            if let Some(ref wid) = args.window_id {
                validate_identifier("window_id", wid)?;
            }
            let ws = backend.open_workspace(&args.name, args.window_id.as_deref())?;
            serialize_result(&ws)
        }
        ToolName::SwitchWorkspace => {
            let args: SwitchWorkspaceArgs = parse_args(arguments)?;
            validate_identifier("workspace_id", &args.workspace_id)?;
            backend.switch_workspace(&args.workspace_id)?;
            serialize_result(&json!({ "ok": true, "workspace_id": args.workspace_id }))
        }
        ToolName::NewTab => {
            let args: NewTabArgs = parse_args(arguments)?;
            validate_identifier("session_id", &args.session_id)?;
            if let Some(ref title) = args.title {
                validate_identifier("title", title)?;
            }
            let tab = backend.new_tab(&args.session_id, args.title.as_deref())?;
            serialize_result(&tab)
        }
        ToolName::SplitPane => {
            let args: SplitPaneArgs = parse_args(arguments)?;
            validate_identifier("pane_id", &args.pane_id)?;
            let pane = backend.split_pane(&args.pane_id, args.direction)?;
            serialize_result(&pane)
        }
        ToolName::FocusPane => {
            let args: FocusPaneArgs = parse_args(arguments)?;
            validate_identifier("pane_id", &args.pane_id)?;
            backend.focus_pane(&args.pane_id)?;
            serialize_result(&json!({ "ok": true, "pane_id": args.pane_id }))
        }
        ToolName::SendInput => {
            let args: SendInputArgs = parse_args(arguments)?;
            validate_identifier("pane_id", &args.pane_id)?;
            if args.data.is_empty() {
                return Err(McpError::InvalidArguments(
                    "data must not be empty".to_owned(),
                ));
            }
            if args.data.len() > MAX_SEND_INPUT_BYTES {
                return Err(McpError::InvalidArguments(format!(
                    "data exceeds maximum length of {MAX_SEND_INPUT_BYTES} bytes"
                )));
            }
            if args.data.contains('\0') {
                return Err(McpError::InvalidArguments(
                    "data must not contain NUL bytes".to_owned(),
                ));
            }
            backend.send_input(&args.pane_id, &args.data)?;
            serialize_result(&json!({ "ok": true, "pane_id": args.pane_id }))
        }
        ToolName::RunCommand => {
            let args: RunCommandArgs = parse_args(arguments)?;
            validate_identifier("pane_id", &args.pane_id)?;
            if args.command.is_empty() {
                return Err(McpError::InvalidArguments(
                    "command must not be empty".to_owned(),
                ));
            }
            if args.command.len() > MAX_RUN_COMMAND_BYTES {
                return Err(McpError::InvalidArguments(format!(
                    "command exceeds maximum length of {MAX_RUN_COMMAND_BYTES} bytes"
                )));
            }
            if args
                .command
                .bytes()
                .any(|b| matches!(b, b'\0' | b'\r' | b'\n' | 0x1b))
                || args.command.chars().any(char::is_control)
            {
                return Err(McpError::InvalidArguments(
                    "command must not contain control characters, newlines, or escape bytes"
                        .to_owned(),
                ));
            }
            backend.run_command(&args.pane_id, &args.command)?;
            serialize_result(&json!({ "ok": true, "pane_id": args.pane_id }))
        }
    }
}
