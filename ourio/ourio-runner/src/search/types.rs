//! Snapshot records, IPC request/response envelopes, and activation payloads for OuroSearch.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Snapshot entry representing an Ourio workspace.
///
/// # Examples
///
/// ```
/// use ourio_runner::WorkspaceRecord;
///
/// let ws = WorkspaceRecord {
///     id: "ws-1".to_owned(),
///     title: "Core".to_owned(),
///     subtitle: None,
///     cwd_label: Some("projects/core".to_owned()),
///     active: true,
///     tab_count: 2,
/// };
/// assert_eq!(ws.id, "ws-1");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRecord {
    /// Stable workspace identifier.
    pub id: String,
    /// Display title of the workspace.
    pub title: String,
    /// Optional descriptive subtitle.
    pub subtitle: Option<String>,
    /// Optional sanitized working-directory label.
    pub cwd_label: Option<String>,
    /// Whether this workspace is currently active.
    pub active: bool,
    /// Number of open tabs in this workspace.
    pub tab_count: usize,
}

/// Snapshot entry representing a Zellij session managed or observed by Ourio.
///
/// # Examples
///
/// ```
/// use ourio_runner::ZellijSessionRecord;
///
/// let session = ZellijSessionRecord {
///     name: "dev".to_owned(),
///     workspace_id: Some("ws-1".to_owned()),
///     pane_count: 3,
///     attached: true,
///     exited: false,
/// };
/// assert_eq!(session.name, "dev");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZellijSessionRecord {
    /// Zellij session name.
    pub name: String,
    /// Optional Ourio workspace associated with this session.
    pub workspace_id: Option<String>,
    /// Number of panes inside the session.
    pub pane_count: usize,
    /// Whether a client is currently attached to the session.
    pub attached: bool,
    /// Whether the session is exited (resurrectable).
    pub exited: bool,
}

/// Snapshot entry representing an open Ourio terminal tab.
///
/// # Examples
///
/// ```
/// use ourio_runner::TabRecord;
///
/// let tab = TabRecord {
///     id: "tab-1".to_owned(),
///     workspace_id: "ws-1".to_owned(),
///     title: "Build".to_owned(),
///     pane_id: Some("pane-1".to_owned()),
///     active: true,
/// };
/// assert_eq!(tab.id, "tab-1");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabRecord {
    /// Stable tab identifier.
    pub id: String,
    /// Owning workspace identifier.
    pub workspace_id: String,
    /// Raw tab title (sanitized before exposure).
    pub title: String,
    /// Optional active pane identifier for incognito filtering.
    pub pane_id: Option<String>,
    /// Whether this tab is active in its workspace.
    pub active: bool,
}

/// Snapshot entry representing a recent shell command (e.g. from Atuin sidecar history).
///
/// Implements a redacted [`fmt::Debug`] so raw command text is never leaked into logs.
///
/// # Examples
///
/// ```
/// use ourio_runner::RecentCommandRecord;
///
/// let cmd = RecentCommandRecord {
///     id: "cmd-1".to_owned(),
///     command: "cargo check".to_owned(),
///     workspace_id: Some("ws-1".to_owned()),
///     pane_id: Some("pane-1".to_owned()),
///     exit_code: Some(0),
///     timestamp_secs: 1_700_000_000,
///     incognito: false,
/// };
/// assert_eq!(cmd.id, "cmd-1");
/// assert!(!format!("{cmd:?}").contains("cargo check"));
/// ```
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentCommandRecord {
    /// Stable history entry identifier.
    pub id: String,
    /// Raw command text (filtered by privacy rules and sanitized before display).
    pub command: String,
    /// Optional workspace where the command ran.
    pub workspace_id: Option<String>,
    /// Optional pane where the command ran.
    pub pane_id: Option<String>,
    /// Optional exit status of the command.
    pub exit_code: Option<i32>,
    /// Unix epoch timestamp in seconds when the command ran.
    pub timestamp_secs: u64,
    /// Whether the command was recorded in incognito mode.
    pub incognito: bool,
}

impl fmt::Debug for RecentCommandRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecentCommandRecord")
            .field("id", &self.id)
            .field("command", &"<redacted>")
            .field("workspace_id", &self.workspace_id)
            .field("pane_id", &self.pane_id)
            .field("exit_code", &self.exit_code)
            .field("timestamp_secs", &self.timestamp_secs)
            .field("incognito", &self.incognito)
            .finish()
    }
}

/// Complete searchable snapshot of Ourio state supplied to [`crate::OuroSearchProvider`].
///
/// Implements a redacted [`fmt::Debug`] reporting only collection counts.
///
/// # Examples
///
/// ```
/// use ourio_runner::RunnerIndexSnapshot;
///
/// let snapshot = RunnerIndexSnapshot::default();
/// assert!(snapshot.workspaces.is_empty());
/// ```
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerIndexSnapshot {
    /// Known Ourio workspaces.
    pub workspaces: Vec<WorkspaceRecord>,
    /// Known Zellij sessions.
    pub zellij_sessions: Vec<ZellijSessionRecord>,
    /// Open terminal tabs.
    pub tabs: Vec<TabRecord>,
    /// Recent commands (indexed only when opted in and permitted by privacy policy).
    pub recent_commands: Vec<RecentCommandRecord>,
}

impl fmt::Debug for RunnerIndexSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunnerIndexSnapshot")
            .field("workspaces_len", &self.workspaces.len())
            .field("zellij_sessions_len", &self.zellij_sessions.len())
            .field("tabs_len", &self.tabs.len())
            .field("recent_commands_len", &self.recent_commands.len())
            .finish()
    }
}

/// Category of an OuroSearch runner result item.
///
/// # Examples
///
/// ```
/// use ourio_runner::RunnerResultKind;
///
/// assert_eq!(RunnerResultKind::Workspace, RunnerResultKind::Workspace);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerResultKind {
    /// An Ourio workspace.
    Workspace,
    /// A Zellij multiplexer session.
    ZellijSession,
    /// An open Ourio terminal tab.
    Tab,
    /// A recent shell command (opt-in only).
    RecentCommand,
}

impl RunnerResultKind {
    /// Deterministic priority rank (lower sorts earlier on ties).
    pub(crate) const fn priority_rank(self) -> u8 {
        match self {
            Self::Workspace => 0,
            Self::ZellijSession => 1,
            Self::Tab => 2,
            Self::RecentCommand => 3,
        }
    }

    /// Small ranking boost favoring structural navigation targets over history lines.
    pub(crate) const fn kind_score_boost(self) -> u32 {
        match self {
            Self::Workspace => 30,
            Self::ZellijSession => 20,
            Self::Tab => 10,
            Self::RecentCommand => 0,
        }
    }
}

/// Typed activation action returned with each [`RunnerResult`].
///
/// # Examples
///
/// ```
/// use ourio_runner::RunnerActivation;
///
/// let act = RunnerActivation::FocusWorkspace { workspace_id: "ws-1".to_owned() };
/// assert!(matches!(act, RunnerActivation::FocusWorkspace { .. }));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RunnerActivation {
    /// Focus an Ourio workspace.
    FocusWorkspace {
        /// Target workspace identifier.
        workspace_id: String,
    },
    /// Attach or switch to a Zellij session.
    AttachZellijSession {
        /// Target Zellij session name.
        session_name: String,
    },
    /// Focus a specific tab within a workspace.
    FocusTab {
        /// Owning workspace identifier.
        workspace_id: String,
        /// Target tab identifier.
        tab_id: String,
    },
    /// Insert a command into the active or specified workspace terminal.
    InsertCommand {
        /// Sanitized command string to insert.
        command: String,
        /// Optional target workspace identifier.
        workspace_id: Option<String>,
    },
}

/// A single ranked, sanitized result returned by [`crate::OuroSearchProvider`].
///
/// # Examples
///
/// ```
/// use ourio_runner::{RunnerActivation, RunnerResult, RunnerResultKind};
///
/// let item = RunnerResult {
///     id: "workspace:ws-1".to_owned(),
///     kind: RunnerResultKind::Workspace,
///     title: "Core".to_owned(),
///     subtitle: "Workspace (2 tabs)".to_owned(),
///     score: 800,
///     activation: RunnerActivation::FocusWorkspace { workspace_id: "ws-1".to_owned() },
/// };
/// assert_eq!(item.title, "Core");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerResult {
    /// Unique result identifier within the provider response.
    pub id: String,
    /// Result category.
    pub kind: RunnerResultKind,
    /// Sanitized primary display title.
    pub title: String,
    /// Sanitized secondary display subtitle.
    pub subtitle: String,
    /// Deterministic relevance score (higher is better).
    pub score: u32,
    /// Typed activation payload executed when the user selects this result.
    pub activation: RunnerActivation,
}

/// JSON IPC request envelope received from OuroSearch on Linux.
///
/// Rejects unknown fields to keep the IPC contract strict.
///
/// # Examples
///
/// ```
/// use ourio_runner::RunnerQueryRequest;
///
/// let req = RunnerQueryRequest { query: "core".to_owned(), max_results: 10 };
/// assert_eq!(req.max_results, 10);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerQueryRequest {
    /// User query string.
    pub query: String,
    /// Maximum number of results to return (clamped to [`crate::MAX_RUNNER_RESULTS`]).
    pub max_results: usize,
}

/// JSON IPC response envelope returned to OuroSearch on Linux.
///
/// # Examples
///
/// ```
/// use ourio_runner::RunnerQueryResponse;
///
/// let resp = RunnerQueryResponse { query: "core".to_owned(), results: Vec::new() };
/// assert!(resp.results.is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerQueryResponse {
    /// Echoed sanitized query string.
    pub query: String,
    /// Ranked list of matching runner results.
    pub results: Vec<RunnerResult>,
}
