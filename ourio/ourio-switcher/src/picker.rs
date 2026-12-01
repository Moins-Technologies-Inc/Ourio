//! Unified `OurioPicker` compatibility engine shared by the embedded native switcher
//! and the standalone `OurioPicker` CLI.

use std::collections::HashSet;

use ourio_workspace::{WorkspaceId, WorkspaceRegistry};
use serde::{Deserialize, Serialize};

use crate::channel::{SwitcherEvent, SwitcherEventReceiver};
use crate::error::SwitcherError;
use crate::model::{
    AttentionCounts, SessionLifecycle, SessionSnapshot, SwitcherSnapshot,
};
use crate::overview::{OverviewAction, OverviewKey, WorkspaceOverview};
use crate::sanitize::{sanitize_label, sanitize_multiline, validate_session_name};
use crate::sidebar::{SidebarMode, SidebarState};

const NO_SESSIONS_MARKER: &str = "No active zellij sessions found.";

/// Execution mode for [`PickerAdapter`].
///
/// # Examples
///
/// ```
/// use ourio_switcher::PickerMode;
///
/// assert_ne!(PickerMode::NativeSwitcher, PickerMode::StandaloneCli);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickerMode {
    /// Embedded native Ourio sidebar / overview switcher.
    NativeSwitcher,
    /// Standalone `OurioPicker` terminal CLI.
    StandaloneCli,
}

impl PickerMode {
    /// Returns a static label for structured logging.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::PickerMode;
    ///
    /// assert_eq!(PickerMode::StandaloneCli.as_str(), "standalone-cli");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeSwitcher => "native-switcher",
            Self::StandaloneCli => "standalone-cli",
        }
    }
}

/// Unified session and workspace workflows supported by both [`PickerMode::NativeSwitcher`]
/// and [`PickerMode::StandaloneCli`].
///
/// # Examples
///
/// ```
/// use ourio_switcher::PickerWorkflow;
///
/// let wf = PickerWorkflow::OpenPlainShell;
/// assert_eq!(wf.kind(), "open-plain-shell");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickerWorkflow {
    /// Attach to an existing running or current Zellij session.
    AttachSession {
        /// Validated Zellij session name.
        session: String,
    },
    /// Create a new Zellij session, optionally named and optionally linked to a workspace.
    CreateSession {
        /// Optional explicit session name (`None` lets Zellij auto-name it).
        name: Option<String>,
        /// Optional workspace to associate with the created session.
        workspace_id: Option<WorkspaceId>,
    },
    /// Switch to an existing Ourio workspace.
    SwitchWorkspace {
        /// Target workspace identifier.
        workspace_id: WorkspaceId,
    },
    /// Force-delete/kill an existing Zellij session.
    KillSession {
        /// Target Zellij session name.
        session: String,
    },
    /// Resurrect an exited Zellij session.
    ResurrectSession {
        /// Target exited Zellij session name.
        session: String,
    },
    /// Open the user's plain login/interactive shell without Zellij.
    OpenPlainShell,
}

impl PickerWorkflow {
    /// Returns a static label describing the workflow kind for structured logging.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::PickerWorkflow;
    ///
    /// assert_eq!(PickerWorkflow::OpenPlainShell.kind(), "open-plain-shell");
    /// ```
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::AttachSession { .. } => "attach-session",
            Self::CreateSession { .. } => "create-session",
            Self::SwitchWorkspace { .. } => "switch-workspace",
            Self::KillSession { .. } => "kill-session",
            Self::ResurrectSession { .. } => "resurrect-session",
            Self::OpenPlainShell => "open-plain-shell",
        }
    }
}

/// Pure, deterministic argv specification for launching an external command.
///
/// # Examples
///
/// ```
/// use ourio_switcher::PickerCommandSpec;
///
/// let spec = PickerCommandSpec {
///     program: "zellij".to_owned(),
///     args: vec!["options".to_owned()],
/// };
/// assert_eq!(spec.program, "zellij");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerCommandSpec {
    /// Executable name or path.
    pub program: String,
    /// Ordered argument list (never interpolated through a shell).
    pub args: Vec<String>,
}

/// Resolved execution plan returned by [`PickerAdapter::plan_workflow`].
///
/// # Examples
///
/// ```
/// use ourio_switcher::PickerExecutionPlan;
///
/// assert_eq!(PickerExecutionPlan::ExecPlainShell, PickerExecutionPlan::ExecPlainShell);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickerExecutionPlan {
    /// Switch the active workspace directly inside the native Ourio UI.
    NativeWorkspaceSwitch {
        /// Target workspace identifier.
        workspace_id: WorkspaceId,
        /// Optional bound Zellij session to focus or attach.
        bound_session: Option<String>,
    },
    /// Spawn or exec an external command with validated argv.
    SpawnCommand(PickerCommandSpec),
    /// Replace or open a plain user shell without Zellij.
    ExecPlainShell,
}

/// Unified compatibility engine driving both the native switcher and standalone
/// `OurioPicker` CLI from one shared discovery, filtering, and workflow model.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{PickerAdapter, PickerExecutionPlan, PickerMode, PickerWorkflow};
///
/// let adapter = PickerAdapter::new(PickerMode::StandaloneCli);
/// let plan = adapter.plan_workflow(&PickerWorkflow::OpenPlainShell)?;
/// assert_eq!(plan, PickerExecutionPlan::ExecPlainShell);
/// # Ok::<(), ourio_switcher::SwitcherError>(())
/// ```
#[derive(Debug, Clone)]
pub struct PickerAdapter {
    mode: PickerMode,
    sidebar: SidebarState,
    overview: WorkspaceOverview,
    revision: u64,
}

impl PickerAdapter {
    /// Creates a new [`PickerAdapter`] in the given [`PickerMode`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    ///
    /// let adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// assert_eq!(adapter.mode(), PickerMode::NativeSwitcher);
    /// ```
    #[must_use]
    pub fn new(mode: PickerMode) -> Self {
        Self {
            mode,
            sidebar: SidebarState::new(SidebarMode::Expanded),
            overview: WorkspaceOverview::default(),
            revision: 0,
        }
    }

    /// Returns the active [`PickerMode`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    ///
    /// assert_eq!(PickerAdapter::new(PickerMode::StandaloneCli).mode(), PickerMode::StandaloneCli);
    /// ```
    #[must_use]
    pub const fn mode(&self) -> PickerMode {
        self.mode
    }

    /// Parses stdout from `zellij list-sessions --no-formatting` into sanitized
    /// [`SessionSnapshot`] entries, placing running/current sessions before exited
    /// sessions and discarding invalid or duplicate session names.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, SessionLifecycle};
    ///
    /// let raw = "old [Created 2d ago] (EXITED - attach to resurrect)\nmain [Created 5s ago] (current)\n";
    /// let sessions = PickerAdapter::parse_zellij_sessions(raw);
    /// assert_eq!(sessions.len(), 2);
    /// assert_eq!(sessions[0].name, "main");
    /// assert_eq!(sessions[0].lifecycle, SessionLifecycle::Current);
    /// assert_eq!(sessions[1].name, "old");
    /// assert_eq!(sessions[1].lifecycle, SessionLifecycle::Exited);
    /// ```
    #[must_use]
    pub fn parse_zellij_sessions(raw_output: &str) -> Vec<SessionSnapshot> {
        let mut running = Vec::new();
        let mut exited = Vec::new();
        let mut seen = HashSet::new();

        // Strip multi-line OSC/DCS/APC/PM/SOS across the entire output before
        // splitting lines so an embedded newline inside a control string cannot
        // spoof a session entry.
        let sanitized_output = sanitize_multiline(raw_output);

        for raw_line in sanitized_output.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.eq_ignore_ascii_case(NO_SESSIONS_MARKER) {
                continue;
            }

            let mut parts = line.splitn(2, char::is_whitespace);
            let Some(token) = parts.next() else {
                continue;
            };
            let Ok(valid_name) = validate_session_name(token) else {
                continue;
            };
            let rest = parts.next().unwrap_or("");
            if !rest.contains("[Created ") {
                continue;
            }
            if !seen.insert(valid_name.clone()) {
                continue;
            }

            let lifecycle = if rest.contains("(EXITED") {
                SessionLifecycle::Exited
            } else if rest.contains("(current)") {
                SessionLifecycle::Current
            } else {
                SessionLifecycle::Running
            };

            let snap = SessionSnapshot::new(
                valid_name,
                lifecycle,
                Vec::new(),
                None,
                AttentionCounts::default(),
            );
            if lifecycle == SessionLifecycle::Exited {
                exited.push(snap);
            } else {
                running.push(snap);
            }
        }

        running.extend(exited);
        running
    }

    /// Synchronizes both the sidebar and overview models from a [`WorkspaceRegistry`]
    /// and discovered Zellij sessions, returning the built [`SwitcherSnapshot`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    /// use ourio_workspace::WorkspaceRegistry;
    ///
    /// let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// let snap = adapter.sync_from_registry_and_sessions(&WorkspaceRegistry::new(), vec![], None, None);
    /// assert_eq!(snap.revision, 1);
    /// ```
    pub fn sync_from_registry_and_sessions(
        &mut self,
        registry: &WorkspaceRegistry,
        sessions: Vec<SessionSnapshot>,
        active_workspace: Option<WorkspaceId>,
        active_session: Option<String>,
    ) -> SwitcherSnapshot {
        self.revision = self.revision.saturating_add(1);
        let snapshot = SwitcherSnapshot::from_registry(
            self.revision,
            registry,
            sessions,
            active_workspace,
            active_session,
        );
        self.overview.update_snapshot(&snapshot);
        self.sidebar.apply_snapshot(snapshot.clone());
        snapshot
    }

    /// Applies a single [`SwitcherEvent`] to both [`SidebarState`] and
    /// [`WorkspaceOverview`], keeping both views synchronized.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode, SwitcherEvent, SwitcherSnapshot};
    ///
    /// let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// let mut snap = SwitcherSnapshot::default();
    /// snap.revision = 3;
    /// adapter.apply_event(SwitcherEvent::Snapshot(snap));
    /// assert_eq!(adapter.sidebar().snapshot_revision(), 3);
    /// ```
    pub fn apply_event(&mut self, event: SwitcherEvent) {
        let refresh_overview = !matches!(event, SwitcherEvent::DiscoveryError { .. });
        if let SwitcherEvent::Snapshot(ref snap) = event {
            self.revision = self.revision.max(snap.revision);
        }
        self.sidebar.apply_event(event);
        if refresh_overview {
            self.overview.update_snapshot(self.sidebar.snapshot());
        }
    }

    /// Non-blockingly drains pending events from `receiver` (capped to the channel
    /// capacity), applies them to [`SidebarState`], and refreshes
    /// [`WorkspaceOverview`] once when any state-changing event was processed.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{
    ///     PickerAdapter, PickerMode, SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot,
    /// };
    ///
    /// let (tx, rx) = SwitcherEventChannel::bounded(4)?;
    /// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
    /// let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// assert_eq!(adapter.drain_channel(&rx), 1);
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    pub fn drain_channel(&mut self, receiver: &SwitcherEventReceiver) -> usize {
        let pending = receiver.drain_pending();
        let count = pending.len();
        let mut refresh_overview = false;
        for event in pending {
            if !matches!(event, SwitcherEvent::DiscoveryError { .. }) {
                refresh_overview = true;
            }
            if let SwitcherEvent::Snapshot(ref snap) = event {
                self.revision = self.revision.max(snap.revision);
            }
            self.sidebar.apply_event(event);
        }
        if refresh_overview {
            self.overview.update_snapshot(self.sidebar.snapshot());
        }
        count
    }

    /// Returns a shared reference to the underlying [`WorkspaceOverview`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    ///
    /// let adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// assert!(adapter.overview().filtered_items().is_empty());
    /// ```
    #[must_use]
    pub const fn overview(&self) -> &WorkspaceOverview {
        &self.overview
    }

    /// Returns a mutable reference to the underlying [`WorkspaceOverview`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    ///
    /// let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// adapter.overview_mut().set_filter_query("dev");
    /// assert_eq!(adapter.overview().filter_query(), "dev");
    /// ```
    pub fn overview_mut(&mut self) -> &mut WorkspaceOverview {
        &mut self.overview
    }

    /// Returns a shared reference to the underlying [`SidebarState`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    ///
    /// let adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// assert_eq!(adapter.sidebar().summary().workspace_count, 0);
    /// ```
    #[must_use]
    pub const fn sidebar(&self) -> &SidebarState {
        &self.sidebar
    }

    /// Returns a mutable reference to the underlying [`SidebarState`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode, SidebarMode};
    ///
    /// let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// adapter.sidebar_mut().set_mode(SidebarMode::Compact);
    /// assert_eq!(adapter.sidebar().mode(), SidebarMode::Compact);
    /// ```
    pub fn sidebar_mut(&mut self) -> &mut SidebarState {
        &mut self.sidebar
    }

    /// Confirms the currently highlighted item in [`WorkspaceOverview`] and converts
    /// it into a [`PickerWorkflow`].
    ///
    /// In [`PickerMode::NativeSwitcher`], confirming a workspace or session also
    /// updates the active highlight on [`SidebarState`] and refreshes
    /// [`WorkspaceOverview`] so both views stay synchronized.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    ///
    /// let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    /// assert_eq!(adapter.confirm_selection(), None);
    /// ```
    pub fn confirm_selection(&mut self) -> Option<PickerWorkflow> {
        match self.overview.handle_key(OverviewKey::Confirm) {
            OverviewAction::SwitchWorkspace(workspace_id) => {
                if self.mode == PickerMode::NativeSwitcher {
                    self.sidebar
                        .set_active_workspace(Some(workspace_id.clone()));
                    self.overview.update_snapshot(self.sidebar.snapshot());
                }
                Some(PickerWorkflow::SwitchWorkspace { workspace_id })
            }
            OverviewAction::AttachSession(session) => {
                if self.mode == PickerMode::NativeSwitcher {
                    self.sidebar.set_active_session(Some(session.clone()));
                    self.overview.update_snapshot(self.sidebar.snapshot());
                }
                Some(PickerWorkflow::AttachSession { session })
            }
            OverviewAction::ResurrectSession(session) => {
                Some(PickerWorkflow::ResurrectSession { session })
            }
            OverviewAction::Dismissed | OverviewAction::None => None,
        }
    }

    /// Validates a [`PickerWorkflow`] and resolves it into a deterministic
    /// [`PickerExecutionPlan`] without performing blocking I/O.
    ///
    /// # Errors
    ///
    /// Returns [`SwitcherError::InvalidSessionName`] for malformed session names or
    /// [`SwitcherError::WorkspaceNotFound`] when switching to an unknown workspace.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerExecutionPlan, PickerMode, PickerWorkflow};
    ///
    /// let adapter = PickerAdapter::new(PickerMode::StandaloneCli);
    /// let plan = adapter.plan_workflow(&PickerWorkflow::AttachSession {
    ///     session: "work".to_owned(),
    /// })?;
    /// assert!(matches!(plan, PickerExecutionPlan::SpawnCommand(_)));
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    pub fn plan_workflow(
        &self,
        workflow: &PickerWorkflow,
    ) -> Result<PickerExecutionPlan, SwitcherError> {
        tracing::info!(
            mode = self.mode.as_str(),
            workflow = workflow.kind(),
            "planning picker workflow"
        );

        match workflow {
            PickerWorkflow::AttachSession { session }
            | PickerWorkflow::ResurrectSession { session } => {
                let valid = validate_session_name(session)?;
                Ok(PickerExecutionPlan::SpawnCommand(PickerCommandSpec {
                    program: "zellij".to_owned(),
                    args: vec![
                        "attach".to_owned(),
                        valid,
                        "options".to_owned(),
                        "--on-force-close".to_owned(),
                        "detach".to_owned(),
                    ],
                }))
            }
            PickerWorkflow::CreateSession { name, workspace_id } => {
                if let Some(ws_id) = workspace_id {
                    let exists = self
                        .sidebar
                        .snapshot()
                        .workspaces
                        .iter()
                        .any(|w| &w.id == ws_id);
                    if !exists {
                        return Err(SwitcherError::WorkspaceNotFound {
                            id: ws_id.clone(),
                        });
                    }
                }
                let args = match name {
                    Some(raw) => {
                        let valid = validate_session_name(raw)?;
                        vec![
                            "attach".to_owned(),
                            "--create".to_owned(),
                            valid,
                            "options".to_owned(),
                            "--on-force-close".to_owned(),
                            "detach".to_owned(),
                        ]
                    }
                    None => vec![
                        "options".to_owned(),
                        "--on-force-close".to_owned(),
                        "detach".to_owned(),
                    ],
                };
                Ok(PickerExecutionPlan::SpawnCommand(PickerCommandSpec {
                    program: "zellij".to_owned(),
                    args,
                }))
            }
            PickerWorkflow::KillSession { session } => {
                let valid = validate_session_name(session)?;
                Ok(PickerExecutionPlan::SpawnCommand(PickerCommandSpec {
                    program: "zellij".to_owned(),
                    args: vec!["delete-session".to_owned(), "--force".to_owned(), valid],
                }))
            }
            PickerWorkflow::SwitchWorkspace { workspace_id } => {
                let ws = self
                    .sidebar
                    .snapshot()
                    .workspaces
                    .iter()
                    .find(|w| &w.id == workspace_id)
                    .ok_or_else(|| SwitcherError::WorkspaceNotFound {
                        id: workspace_id.clone(),
                    })?;

                match self.mode {
                    PickerMode::NativeSwitcher => {
                        let bound_session = ws
                            .bound_session
                            .as_deref()
                            .map(validate_session_name)
                            .transpose()?;
                        Ok(PickerExecutionPlan::NativeWorkspaceSwitch {
                            workspace_id: workspace_id.clone(),
                            bound_session,
                        })
                    }
                    PickerMode::StandaloneCli => {
                        let target_session = ws
                            .bound_session
                            .as_deref()
                            .unwrap_or_else(|| ws.id.as_str());
                        let valid = validate_session_name(target_session)?;
                        Ok(PickerExecutionPlan::SpawnCommand(PickerCommandSpec {
                            program: "zellij".to_owned(),
                            args: vec![
                                "attach".to_owned(),
                                "--create".to_owned(),
                                valid,
                                "options".to_owned(),
                                "--on-force-close".to_owned(),
                                "detach".to_owned(),
                            ],
                        }))
                    }
                }
            }
            PickerWorkflow::OpenPlainShell => Ok(PickerExecutionPlan::ExecPlainShell),
        }
    }

    /// Renders plain, sanitized, width- and height-bounded lines for
    /// [`PickerMode::StandaloneCli`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{PickerAdapter, PickerMode};
    ///
    /// let adapter = PickerAdapter::new(PickerMode::StandaloneCli);
    /// let lines = adapter.render_cli_lines(40, 8);
    /// assert!(!lines.is_empty());
    /// assert!(lines.len() <= 8);
    /// ```
    #[must_use]
    pub fn render_cli_lines(&self, width: u16, height: u16) -> Vec<String> {
        if width == 0 || height == 0 {
            return Vec::new();
        }
        let max_w = usize::from(width);
        let max_h = usize::from(height);

        let mut lines = Vec::new();
        let header = if self.overview.filter_query().is_empty() {
            "Ourio Switcher".to_owned()
        } else {
            format!("Ourio Switcher [/{}]", self.overview.filter_query())
        };
        lines.push(truncate_chars(&sanitize_label(&header), max_w));

        let footer_budget = usize::from(max_h >= 4);
        let available = max_h
            .saturating_sub(lines.len())
            .saturating_sub(footer_budget);

        let items = self.overview.filtered_items();
        let selected = self.overview.selected_index().unwrap_or(0);
        let start = if items.len() <= available || available == 0 {
            0
        } else {
            let half = available / 2;
            selected
                .saturating_sub(half)
                .min(items.len().saturating_sub(available))
        };

        for (offset, item) in items.iter().skip(start).take(available).enumerate() {
            let idx = start.saturating_add(offset);
            let marker = if Some(idx) == self.overview.selected_index() {
                "> "
            } else {
                "  "
            };
            let badge = if item.attention.has_attention() {
                format!(" [!{}]", item.attention.total())
            } else {
                String::new()
            };
            let row = format!("{marker}{} ({}){badge}", item.label, item.subtitle);
            lines.push(truncate_chars(&sanitize_label(&row), max_w));
        }

        if footer_budget == 1 && lines.len() < max_h {
            lines.push(truncate_chars(
                "Enter: open | n: new | k: kill | Esc: shell",
                max_w,
            ));
        }

        lines.truncate(max_h);
        lines
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 1 {
        return text.chars().take(max_chars).collect();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('~');
    out
}
