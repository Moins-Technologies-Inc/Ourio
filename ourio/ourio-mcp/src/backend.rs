//! Synchronous backend trait, in-memory test backend, and `ourio-automation` adapters.

use std::fmt;
use std::sync::{Arc, RwLock};

use ourio_automation::{
    AutomationBackend, PaneInfo, ServerStatus, SessionInfo, TabInfo, WindowInfo, WorkspaceInfo,
};
use serde::{Deserialize, Serialize};

use crate::error::McpError;

/// Direction for splitting a terminal pane via `ourio_split_pane`.
///
/// # Examples
///
/// ```
/// use ourio_mcp::SplitDirection;
///
/// assert_eq!(SplitDirection::Horizontal.as_str(), "horizontal");
/// assert_eq!(SplitDirection::Vertical.as_str(), "vertical");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDirection {
    /// Split horizontally (top/bottom panes).
    Horizontal,
    /// Split vertically (left/right panes).
    Vertical,
}

impl SplitDirection {
    /// Returns the lowercase wire name of the split direction.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::SplitDirection;
    ///
    /// assert_eq!(SplitDirection::Vertical.as_str(), "vertical");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }
}

/// Synchronous backend interface invoked by [`crate::McpServer`].
pub trait McpBackend: Send + Sync + 'static {
    /// Returns `true` if this backend supports extended layout creation tools
    /// (`ourio_open_workspace`, `ourio_new_tab`, `ourio_split_pane`).
    ///
    /// Defaults to `false` (fail-closed) so backends that do not implement these
    /// operations do not advertise them in `tools/list`.
    fn supports_extended_layout(&self) -> bool {
        false
    }

    /// Returns high-level server and layout counts (`ourio_status`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] if the underlying backend or transport fails.
    fn status(&self, control_enabled: bool) -> Result<ServerStatus, McpError>;

    /// Lists open windows (`ourio_list_windows`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] if the underlying backend or transport fails.
    fn list_windows(&self) -> Result<Vec<WindowInfo>, McpError>;

    /// Lists workspaces (`ourio_list_workspaces`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] if the underlying backend or transport fails.
    fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>, McpError>;

    /// Lists multiplexer sessions (`ourio_list_sessions`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] if the underlying backend or transport fails.
    fn list_sessions(&self) -> Result<Vec<SessionInfo>, McpError>;

    /// Lists tabs (`ourio_list_tabs`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] if the underlying backend or transport fails.
    fn list_tabs(&self) -> Result<Vec<TabInfo>, McpError>;

    /// Lists panes (`ourio_list_panes`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] if the underlying backend or transport fails.
    fn list_panes(&self) -> Result<Vec<PaneInfo>, McpError>;

    /// Creates or opens a workspace (`ourio_open_workspace`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError::UnsupportedOperation`] if the backend does not support extended
    /// layout creation, [`McpError::NotFound`] if `window_id` does not exist, or another
    /// [`McpError`] on backend failure.
    fn open_workspace(
        &self,
        name: &str,
        window_id: Option<&str>,
    ) -> Result<WorkspaceInfo, McpError>;

    /// Switches focus to an existing workspace (`ourio_switch_workspace`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError::NotFound`] if `workspace_id` does not exist, or another
    /// [`McpError`] on authorization or transport failure.
    fn switch_workspace(&self, workspace_id: &str) -> Result<(), McpError>;

    /// Opens a new tab inside a session (`ourio_new_tab`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError::UnsupportedOperation`] if the backend does not support extended
    /// layout creation, [`McpError::NotFound`] if `session_id` does not exist, or another
    /// [`McpError`] on backend failure.
    fn new_tab(&self, session_id: &str, title: Option<&str>) -> Result<TabInfo, McpError>;

    /// Splits a pane in the specified direction (`ourio_split_pane`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError::UnsupportedOperation`] if the backend does not support extended
    /// layout creation, [`McpError::NotFound`] if `pane_id` does not exist, or another
    /// [`McpError`] on backend failure.
    fn split_pane(&self, pane_id: &str, direction: SplitDirection) -> Result<PaneInfo, McpError>;

    /// Focuses an existing pane (`ourio_focus_pane`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError::NotFound`] if `pane_id` does not exist, or another
    /// [`McpError`] on authorization or transport failure.
    fn focus_pane(&self, pane_id: &str) -> Result<(), McpError>;

    /// Sends raw input text to a pane (`ourio_send_input`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError::NotFound`] if `pane_id` does not exist, or another
    /// [`McpError`] on authorization or transport failure.
    fn send_input(&self, pane_id: &str, data: &str) -> Result<(), McpError>;

    /// Executes a command line in a pane (`ourio_run_command`).
    ///
    /// # Errors
    ///
    /// Returns [`McpError::NotFound`] if `pane_id` does not exist, or another
    /// [`McpError`] on authorization or transport failure.
    fn run_command(&self, pane_id: &str, command: &str) -> Result<(), McpError>;
}

/// Adapter wrapping any synchronous [`AutomationBackend`] as an [`McpBackend`].
///
/// # Examples
///
/// ```
/// use ourio_automation::InMemoryBackend;
/// use ourio_mcp::{AutomationBackendAdapter, McpBackend};
/// use std::sync::Arc;
///
/// let adapter = AutomationBackendAdapter::new(Arc::new(InMemoryBackend::new()));
/// let status = adapter.status(false).unwrap();
/// assert_eq!(status.windows, 0);
/// ```
pub struct AutomationBackendAdapter<B> {
    inner: Arc<B>,
}

impl<B> fmt::Debug for AutomationBackendAdapter<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutomationBackendAdapter")
            .finish_non_exhaustive()
    }
}

impl<B> AutomationBackendAdapter<B> {
    /// Wraps an existing [`AutomationBackend`] handle.
    #[must_use]
    pub const fn new(inner: Arc<B>) -> Self {
        Self { inner }
    }
}

impl<B: AutomationBackend> McpBackend for AutomationBackendAdapter<B> {
    fn supports_extended_layout(&self) -> bool {
        false
    }

    fn status(&self, control_enabled: bool) -> Result<ServerStatus, McpError> {
        self.inner.status(control_enabled).map_err(McpError::from)
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, McpError> {
        self.inner.list_windows().map_err(McpError::from)
    }

    fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>, McpError> {
        self.inner.list_workspaces().map_err(McpError::from)
    }

    fn list_sessions(&self) -> Result<Vec<SessionInfo>, McpError> {
        self.inner.list_sessions().map_err(McpError::from)
    }

    fn list_tabs(&self) -> Result<Vec<TabInfo>, McpError> {
        self.inner.list_tabs().map_err(McpError::from)
    }

    fn list_panes(&self) -> Result<Vec<PaneInfo>, McpError> {
        self.inner.list_panes().map_err(McpError::from)
    }

    fn open_workspace(
        &self,
        _name: &str,
        _window_id: Option<&str>,
    ) -> Result<WorkspaceInfo, McpError> {
        Err(McpError::UnsupportedOperation(
            "ourio_open_workspace is not implemented by the underlying automation backend"
                .to_owned(),
        ))
    }

    fn switch_workspace(&self, workspace_id: &str) -> Result<(), McpError> {
        self.inner
            .focus_workspace(workspace_id)
            .map_err(McpError::from)
    }

    fn new_tab(&self, _session_id: &str, _title: Option<&str>) -> Result<TabInfo, McpError> {
        Err(McpError::UnsupportedOperation(
            "ourio_new_tab is not implemented by the underlying automation backend".to_owned(),
        ))
    }

    fn split_pane(&self, _pane_id: &str, _direction: SplitDirection) -> Result<PaneInfo, McpError> {
        Err(McpError::UnsupportedOperation(
            "ourio_split_pane is not implemented by the underlying automation backend".to_owned(),
        ))
    }

    fn focus_pane(&self, pane_id: &str) -> Result<(), McpError> {
        self.inner.focus_pane(pane_id).map_err(McpError::from)
    }

    fn send_input(&self, pane_id: &str, data: &str) -> Result<(), McpError> {
        self.inner.send_input(pane_id, data).map_err(McpError::from)
    }

    fn run_command(&self, pane_id: &str, command: &str) -> Result<(), McpError> {
        self.inner
            .run_command(pane_id, command)
            .map_err(McpError::from)
    }
}

#[derive(Default)]
struct InMemoryMcpState {
    windows: Vec<WindowInfo>,
    workspaces: Vec<WorkspaceInfo>,
    sessions: Vec<SessionInfo>,
    tabs: Vec<TabInfo>,
    panes: Vec<PaneInfo>,
    next_id: u64,
    focused_workspace: Option<String>,
    focused_pane: Option<String>,
    recorded_inputs: Vec<(String, String)>,
    recorded_commands: Vec<(String, String)>,
}

/// Full-featured synchronous in-memory [`McpBackend`] for tests and embedding.
///
/// Supports all 13 observation and control tools without needing a live terminal or socket.
///
/// # Examples
///
/// ```
/// use ourio_mcp::{InMemoryMcpBackend, McpBackend};
///
/// let backend = InMemoryMcpBackend::new();
/// assert_eq!(backend.list_panes().unwrap().len(), 0);
/// ```
#[derive(Default)]
pub struct InMemoryMcpBackend {
    state: RwLock<InMemoryMcpState>,
}

impl fmt::Debug for InMemoryMcpBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryMcpBackend").finish_non_exhaustive()
    }
}

impl InMemoryMcpBackend {
    /// Creates an empty in-memory MCP backend.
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

    /// Returns the last workspace focused via [`McpBackend::switch_workspace`].
    #[must_use]
    pub fn focused_workspace(&self) -> Option<String> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.focused_workspace.clone())
    }

    /// Returns the last pane focused via [`McpBackend::focus_pane`].
    #[must_use]
    pub fn focused_pane(&self) -> Option<String> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.focused_pane.clone())
    }

    /// Returns `(pane_id, data)` pairs recorded by [`McpBackend::send_input`].
    #[must_use]
    pub fn recorded_inputs(&self) -> Vec<(String, String)> {
        self.state
            .read()
            .map(|guard| guard.recorded_inputs.clone())
            .unwrap_or_default()
    }

    /// Returns `(pane_id, command)` pairs recorded by [`McpBackend::run_command`].
    #[must_use]
    pub fn recorded_commands(&self) -> Vec<(String, String)> {
        self.state
            .read()
            .map(|guard| guard.recorded_commands.clone())
            .unwrap_or_default()
    }

    fn lock_err() -> McpError {
        McpError::Backend("in-memory MCP backend lock poisoned".to_owned())
    }
}

impl McpBackend for InMemoryMcpBackend {
    fn supports_extended_layout(&self) -> bool {
        true
    }

    fn status(&self, control_enabled: bool) -> Result<ServerStatus, McpError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(ServerStatus {
            pid: std::process::id(),
            protocol_version: ourio_automation::PROTOCOL_VERSION.to_owned(),
            control_enabled,
            windows: guard.windows.len(),
            workspaces: guard.workspaces.len(),
            sessions: guard.sessions.len(),
            tabs: guard.tabs.len(),
            panes: guard.panes.len(),
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, McpError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.windows.clone())
    }

    fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>, McpError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.workspaces.clone())
    }

    fn list_sessions(&self) -> Result<Vec<SessionInfo>, McpError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.sessions.clone())
    }

    fn list_tabs(&self) -> Result<Vec<TabInfo>, McpError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.tabs.clone())
    }

    fn list_panes(&self) -> Result<Vec<PaneInfo>, McpError> {
        let guard = self.state.read().map_err(|_| Self::lock_err())?;
        Ok(guard.panes.clone())
    }

    fn open_workspace(
        &self,
        name: &str,
        window_id: Option<&str>,
    ) -> Result<WorkspaceInfo, McpError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        let target_window = match window_id {
            Some(wid) => {
                if !guard.windows.iter().any(|w| w.id == wid) {
                    return Err(McpError::NotFound(format!("window {wid}")));
                }
                wid.to_owned()
            }
            None => guard
                .windows
                .first()
                .map(|w| w.id.clone())
                .unwrap_or_else(|| "win-default".to_owned()),
        };
        guard.next_id = guard.next_id.saturating_add(1);
        let ws = WorkspaceInfo {
            id: format!("ws-gen-{}", guard.next_id),
            name: name.to_owned(),
            window_id: target_window,
            focused: true,
        };
        for existing in &mut guard.workspaces {
            existing.focused = false;
        }
        guard.focused_workspace = Some(ws.id.clone());
        guard.workspaces.push(ws.clone());
        Ok(ws)
    }

    fn switch_workspace(&self, workspace_id: &str) -> Result<(), McpError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        if !guard.workspaces.iter().any(|ws| ws.id == workspace_id) {
            return Err(McpError::NotFound(format!("workspace {workspace_id}")));
        }
        for ws in &mut guard.workspaces {
            ws.focused = ws.id == workspace_id;
        }
        guard.focused_workspace = Some(workspace_id.to_owned());
        Ok(())
    }

    fn new_tab(&self, session_id: &str, title: Option<&str>) -> Result<TabInfo, McpError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        if !guard.sessions.iter().any(|s| s.id == session_id) {
            return Err(McpError::NotFound(format!("session {session_id}")));
        }
        guard.next_id = guard.next_id.saturating_add(1);
        let tab = TabInfo {
            id: format!("tab-gen-{}", guard.next_id),
            title: title.unwrap_or("shell").to_owned(),
            session_id: session_id.to_owned(),
            active: true,
        };
        for existing in &mut guard.tabs {
            if existing.session_id == session_id {
                existing.active = false;
            }
        }
        guard.tabs.push(tab.clone());
        Ok(tab)
    }

    fn split_pane(&self, pane_id: &str, direction: SplitDirection) -> Result<PaneInfo, McpError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        let Some(tab_id) = guard
            .panes
            .iter()
            .find(|p| p.id == pane_id)
            .map(|p| p.tab_id.clone())
        else {
            return Err(McpError::NotFound(format!("pane {pane_id}")));
        };
        guard.next_id = guard.next_id.saturating_add(1);
        let pane = PaneInfo {
            id: format!("pane-gen-{}", guard.next_id),
            title: format!("split-{}", direction.as_str()),
            tab_id,
            focused: true,
        };
        for existing in &mut guard.panes {
            existing.focused = false;
        }
        guard.focused_pane = Some(pane.id.clone());
        guard.panes.push(pane.clone());
        Ok(pane)
    }

    fn focus_pane(&self, pane_id: &str) -> Result<(), McpError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        if !guard.panes.iter().any(|p| p.id == pane_id) {
            return Err(McpError::NotFound(format!("pane {pane_id}")));
        }
        for pane in &mut guard.panes {
            pane.focused = pane.id == pane_id;
        }
        guard.focused_pane = Some(pane_id.to_owned());
        Ok(())
    }

    fn send_input(&self, pane_id: &str, data: &str) -> Result<(), McpError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        if !guard.panes.iter().any(|p| p.id == pane_id) {
            return Err(McpError::NotFound(format!("pane {pane_id}")));
        }
        guard
            .recorded_inputs
            .push((pane_id.to_owned(), data.to_owned()));
        Ok(())
    }

    fn run_command(&self, pane_id: &str, command: &str) -> Result<(), McpError> {
        let mut guard = self.state.write().map_err(|_| Self::lock_err())?;
        if !guard.panes.iter().any(|p| p.id == pane_id) {
            return Err(McpError::NotFound(format!("pane {pane_id}")));
        }
        guard
            .recorded_commands
            .push((pane_id.to_owned(), command.to_owned()));
        Ok(())
    }
}
