//! Backend trait, domain models, and in-memory test backend for `ourio-automation`.

use std::fmt;
use std::sync::RwLock;

use serde::{Deserialize, Deserializer, Serialize};
use zeroize::Zeroizing;

use crate::error::AutomationError;
use crate::protocol::PROTOCOL_VERSION;

const MAX_IDENTIFIER_BYTES: usize = 256;
const MAX_SEND_INPUT_BYTES: usize = 16_384;
const MAX_RUN_COMMAND_BYTES: usize = 4_096;

fn deserialize_zeroizing<'de, D>(deserializer: D) -> Result<Zeroizing<String>, D::Error>
where
    D: Deserializer<'de>,
{
    String::deserialize(deserializer).map(Zeroizing::new)
}

pub(crate) fn validate_identifier(id: &str) -> Result<(), ()> {
    if id.is_empty() || id.len() > MAX_IDENTIFIER_BYTES || id.chars().any(char::is_control) {
        Err(())
    } else {
        Ok(())
    }
}

/// Summary status returned by `ourio.v1.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStatus {
    /// Process ID of the running Ourio instance.
    pub pid: u32,
    /// Automation protocol namespace version.
    pub protocol_version: String,
    /// Whether mutating `control` RPCs are enabled.
    pub control_enabled: bool,
    /// Number of tracked windows.
    pub windows: usize,
    /// Number of tracked workspaces.
    pub workspaces: usize,
    /// Number of tracked sessions.
    pub sessions: usize,
    /// Number of tracked tabs.
    pub tabs: usize,
    /// Number of tracked panes.
    pub panes: usize,
}

/// Metadata for a terminal window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    /// Stable window identifier.
    pub id: String,
    /// Window title.
    pub title: String,
    /// Whether the window is currently focused.
    pub focused: bool,
}

/// Metadata for a workspace inside a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    /// Stable workspace identifier.
    pub id: String,
    /// Workspace display name.
    pub name: String,
    /// Owning window identifier.
    pub window_id: String,
    /// Whether the workspace is currently focused.
    pub focused: bool,
}

/// Metadata for a multiplexer session inside a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Stable session identifier.
    pub id: String,
    /// Session name.
    pub name: String,
    /// Owning workspace identifier.
    pub workspace_id: String,
    /// Whether the session is active.
    pub active: bool,
}

/// Metadata for a tab inside a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabInfo {
    /// Stable tab identifier.
    pub id: String,
    /// Tab title.
    pub title: String,
    /// Owning session identifier.
    pub session_id: String,
    /// Whether the tab is active.
    pub active: bool,
}

/// Metadata for a terminal pane inside a tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneInfo {
    /// Stable pane identifier.
    pub id: String,
    /// Pane title.
    pub title: String,
    /// Owning tab identifier.
    pub tab_id: String,
    /// Whether the pane is currently focused.
    pub focused: bool,
}

/// Parameters for `ourio.v1.focus_workspace`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FocusWorkspaceParams {
    pub(crate) workspace_id: String,
}

impl FocusWorkspaceParams {
    pub(crate) fn validate(&self) -> Result<(), ()> {
        validate_identifier(&self.workspace_id)
    }
}

/// Parameters for `ourio.v1.focus_pane`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FocusPaneParams {
    pub(crate) pane_id: String,
}

impl FocusPaneParams {
    pub(crate) fn validate(&self) -> Result<(), ()> {
        validate_identifier(&self.pane_id)
    }
}

/// Parameters for `ourio.v1.send_input` with redacted `Debug` and zeroized payload.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SendInputParams {
    pub(crate) pane_id: String,
    #[serde(deserialize_with = "deserialize_zeroizing")]
    pub(crate) data: Zeroizing<String>,
}

impl SendInputParams {
    pub(crate) fn validate(&self) -> Result<(), ()> {
        validate_identifier(&self.pane_id)?;
        if self.data.len() > MAX_SEND_INPUT_BYTES || self.data.contains('\0') {
            return Err(());
        }
        Ok(())
    }
}

impl fmt::Debug for SendInputParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendInputParams")
            .field("pane_id", &self.pane_id)
            .field("data", &"[REDACTED]")
            .finish()
    }
}

/// Parameters for `ourio.v1.run_command` with redacted `Debug` and zeroized payload.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunCommandParams {
    pub(crate) pane_id: String,
    #[serde(deserialize_with = "deserialize_zeroizing")]
    pub(crate) command: Zeroizing<String>,
}

impl RunCommandParams {
    pub(crate) fn validate(&self) -> Result<(), ()> {
        validate_identifier(&self.pane_id)?;
        if self.command.is_empty()
            || self.command.len() > MAX_RUN_COMMAND_BYTES
            || self
                .command
                .bytes()
                .any(|b| matches!(b, b'\0' | b'\r' | b'\n' | 0x1b))
        {
            return Err(());
        }
        Ok(())
    }
}

impl fmt::Debug for RunCommandParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunCommandParams")
            .field("pane_id", &self.pane_id)
            .field("command", &"[REDACTED]")
            .finish()
    }
}

/// Host backend trait implemented by the Ourio UI and multiplexer layer.
pub trait AutomationBackend: Send + Sync + 'static {
    /// Returns high-level server and layout counts.
    fn status(&self, control_enabled: bool) -> Result<ServerStatus, AutomationError>;

    /// Lists all open windows.
    fn list_windows(&self) -> Result<Vec<WindowInfo>, AutomationError>;

    /// Lists all workspaces.
    fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>, AutomationError>;

    /// Lists all multiplexer sessions.
    fn list_sessions(&self) -> Result<Vec<SessionInfo>, AutomationError>;

    /// Lists all tabs.
    fn list_tabs(&self) -> Result<Vec<TabInfo>, AutomationError>;

    /// Lists all panes.
    fn list_panes(&self) -> Result<Vec<PaneInfo>, AutomationError>;

    /// Focuses the workspace identified by `workspace_id`.
    fn focus_workspace(&self, workspace_id: &str) -> Result<(), AutomationError>;

    /// Focuses the pane identified by `pane_id`.
    fn focus_pane(&self, pane_id: &str) -> Result<(), AutomationError>;

    /// Sends raw input bytes/text to the target pane.
    fn send_input(&self, pane_id: &str, data: &str) -> Result<(), AutomationError>;

    /// Runs a command in the target pane.
    fn run_command(&self, pane_id: &str, command: &str) -> Result<(), AutomationError>;
}

#[derive(Default)]
struct InMemoryState {
    windows: Vec<WindowInfo>,
    workspaces: Vec<WorkspaceInfo>,
    sessions: Vec<SessionInfo>,
    tabs: Vec<TabInfo>,
    panes: Vec<PaneInfo>,
    focused_workspace: Option<String>,
    focused_pane: Option<String>,
    recorded_inputs: Vec<(String, String)>,
    recorded_commands: Vec<(String, String)>,
}

/// Thread-safe in-memory [`AutomationBackend`] for testing and embedding.
///
/// ```
/// use ourio_automation::{AutomationBackend, InMemoryBackend};
///
/// let backend = InMemoryBackend::new();
/// let status = backend.status(false).unwrap();
/// assert_eq!(status.windows, 0);
/// ```
#[derive(Default)]
pub struct InMemoryBackend {
    state: RwLock<InMemoryState>,
}

impl InMemoryBackend {
    /// Creates an empty in-memory backend.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the tracked windows, workspaces, sessions, tabs, and panes.
    pub fn seed(
        &self,
        windows: Vec<WindowInfo>,
        workspaces: Vec<WorkspaceInfo>,
        sessions: Vec<SessionInfo>,
        tabs: Vec<TabInfo>,
        panes: Vec<PaneInfo>,
    ) {
        if let Ok(mut guard) = self.state.write() {
            guard.windows = windows;
            guard.workspaces = workspaces;
            guard.sessions = sessions;
            guard.tabs = tabs;
            guard.panes = panes;
        }
    }

    /// Returns the last workspace focused via [`AutomationBackend::focus_workspace`].
    #[must_use]
    pub fn focused_workspace(&self) -> Option<String> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.focused_workspace.clone())
    }

    /// Returns the last pane focused via [`AutomationBackend::focus_pane`].
    #[must_use]
    pub fn focused_pane(&self) -> Option<String> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.focused_pane.clone())
    }

    /// Returns `(pane_id, data)` pairs recorded by [`AutomationBackend::send_input`].
    #[must_use]
    pub fn recorded_inputs(&self) -> Vec<(String, String)> {
        self.state
            .read()
            .map(|guard| guard.recorded_inputs.clone())
            .unwrap_or_default()
    }

    /// Returns `(pane_id, command)` pairs recorded by [`AutomationBackend::run_command`].
    #[must_use]
    pub fn recorded_commands(&self) -> Vec<(String, String)> {
        self.state
            .read()
            .map(|guard| guard.recorded_commands.clone())
            .unwrap_or_default()
    }

    fn lock_err() -> AutomationError {
        AutomationError::Backend("in-memory backend lock poisoned".to_owned())
    }
}

impl AutomationBackend for InMemoryBackend {
    fn status(&self, control_enabled: bool) -> Result<ServerStatus, AutomationError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(ServerStatus {
            pid: std::process::id(),
            protocol_version: PROTOCOL_VERSION.to_owned(),
            control_enabled,
            windows: guard.windows.len(),
            workspaces: guard.workspaces.len(),
            sessions: guard.sessions.len(),
            tabs: guard.tabs.len(),
            panes: guard.panes.len(),
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, AutomationError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.windows.clone())
    }

    fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>, AutomationError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.workspaces.clone())
    }

    fn list_sessions(&self) -> Result<Vec<SessionInfo>, AutomationError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.sessions.clone())
    }

    fn list_tabs(&self) -> Result<Vec<TabInfo>, AutomationError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.tabs.clone())
    }

    fn list_panes(&self) -> Result<Vec<PaneInfo>, AutomationError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.panes.clone())
    }

    fn focus_workspace(&self, workspace_id: &str) -> Result<(), AutomationError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        let found = guard.workspaces.iter().any(|ws| ws.id == workspace_id);
        if !found {
            return Err(AutomationError::NotFound(format!(
                "workspace {workspace_id}"
            )));
        }
        for ws in &mut guard.workspaces {
            ws.focused = ws.id == workspace_id;
        }
        guard.focused_workspace = Some(workspace_id.to_owned());
        Ok(())
    }

    fn focus_pane(&self, pane_id: &str) -> Result<(), AutomationError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        let found = guard.panes.iter().any(|pane| pane.id == pane_id);
        if !found {
            return Err(AutomationError::NotFound(format!("pane {pane_id}")));
        }
        for pane in &mut guard.panes {
            pane.focused = pane.id == pane_id;
        }
        guard.focused_pane = Some(pane_id.to_owned());
        Ok(())
    }

    fn send_input(&self, pane_id: &str, data: &str) -> Result<(), AutomationError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        if !guard.panes.iter().any(|pane| pane.id == pane_id) {
            return Err(AutomationError::NotFound(format!("pane {pane_id}")));
        }
        guard
            .recorded_inputs
            .push((pane_id.to_owned(), data.to_owned()));
        Ok(())
    }

    fn run_command(&self, pane_id: &str, command: &str) -> Result<(), AutomationError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        if !guard.panes.iter().any(|pane| pane.id == pane_id) {
            return Err(AutomationError::NotFound(format!("pane {pane_id}")));
        }
        guard
            .recorded_commands
            .push((pane_id.to_owned(), command.to_owned()));
        Ok(())
    }
}
