//! Native sidebar workspace switcher state, presentation modes, live counts, and
//! attention badges.

use ourio_workspace::WorkspaceId;
use serde::{Deserialize, Serialize};

use crate::channel::{SwitcherEvent, SwitcherEventReceiver};
use crate::model::{
    AttentionCounts, SessionLifecycle, SessionSnapshot, SwitcherSnapshot,
    WorkspaceSnapshot,
};
use crate::sanitize::sanitize_label;

/// Display mode of the native workspace sidebar.
///
/// # Examples
///
/// ```
/// use ourio_switcher::SidebarMode;
///
/// assert_ne!(SidebarMode::Expanded, SidebarMode::Compact);
/// assert_ne!(SidebarMode::Compact, SidebarMode::Hidden);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidebarMode {
    /// Full sidebar showing workspace names, counts, and attention badges.
    #[default]
    Expanded,
    /// Icon-rail compact sidebar with badge indicators.
    Compact,
    /// Sidebar hidden to maximize terminal viewport space.
    Hidden,
}

impl SidebarMode {
    /// Returns a static label for structured logging.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SidebarMode;
    ///
    /// assert_eq!(SidebarMode::Compact.as_str(), "compact");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Expanded => "expanded",
            Self::Compact => "compact",
            Self::Hidden => "hidden",
        }
    }
}

/// Aggregated live counts for the sidebar header and status bar.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SidebarMode, SidebarState};
///
/// let state = SidebarState::new(SidebarMode::Expanded);
/// assert_eq!(state.summary().workspace_count, 0);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarSummary {
    /// Total number of workspaces.
    pub workspace_count: usize,
    /// Total number of discovered Zellij sessions.
    pub session_count: usize,
    /// Number of running or current Zellij sessions.
    pub running_session_count: usize,
    /// Number of exited (resurrectable) Zellij sessions.
    pub exited_session_count: usize,
    /// Total number of tabs across all discovered sessions.
    pub total_tab_count: usize,
    /// Combined unread attention counts across all workspaces and sessions.
    pub total_attention: AttentionCounts,
}

/// Single rendered workspace row in the sidebar.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SidebarMode, SidebarState};
///
/// let state = SidebarState::new(SidebarMode::Expanded);
/// assert!(state.entries().is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarEntry {
    /// Unique workspace identifier.
    pub workspace_id: WorkspaceId,
    /// Sanitized display name.
    pub label: String,
    /// Optional sanitized icon identifier.
    pub icon: Option<String>,
    /// Optional hex accent color.
    pub accent_color: Option<String>,
    /// Optional bound Zellij session name.
    pub bound_session: Option<String>,
    /// Number of live sessions linked to this workspace.
    pub session_count: usize,
    /// Number of open tabs linked to this workspace.
    pub tab_count: usize,
    /// Unread bell/progress/error badge counts.
    pub attention: AttentionCounts,
    /// Whether this workspace is currently active.
    pub is_active: bool,
}

/// Pure, non-blocking state machine for the native sidebar workspace switcher.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SidebarMode, SidebarState};
///
/// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
/// assert_eq!(sidebar.toggle(), SidebarMode::Compact);
/// assert_eq!(sidebar.toggle(), SidebarMode::Expanded);
/// ```
#[derive(Debug, Clone, Default)]
pub struct SidebarState {
    mode: SidebarMode,
    last_visible_mode: SidebarMode,
    snapshot: SwitcherSnapshot,
    last_error: Option<String>,
}

impl SidebarState {
    /// Creates a new [`SidebarState`] in the requested [`SidebarMode`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let sidebar = SidebarState::new(SidebarMode::Compact);
    /// assert_eq!(sidebar.mode(), SidebarMode::Compact);
    /// ```
    #[must_use]
    pub fn new(mode: SidebarMode) -> Self {
        let last_visible_mode = match mode {
            SidebarMode::Hidden => SidebarMode::Expanded,
            visible => visible,
        };
        Self {
            mode,
            last_visible_mode,
            snapshot: SwitcherSnapshot::default(),
            last_error: None,
        }
    }

    /// Returns the active [`SidebarMode`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// assert_eq!(SidebarState::new(SidebarMode::Hidden).mode(), SidebarMode::Hidden);
    /// ```
    #[must_use]
    pub const fn mode(&self) -> SidebarMode {
        self.mode
    }

    /// Explicitly sets the [`SidebarMode`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    /// sidebar.set_mode(SidebarMode::Hidden);
    /// assert_eq!(sidebar.mode(), SidebarMode::Hidden);
    /// ```
    pub fn set_mode(&mut self, mode: SidebarMode) {
        if mode != SidebarMode::Hidden {
            self.last_visible_mode = mode;
        }
        self.mode = mode;
        tracing::debug!(mode = self.mode.as_str(), "sidebar mode updated");
    }

    /// Smoothly toggles between `Expanded` and `Compact`, or restores the last
    /// visible mode when currently `Hidden`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    /// assert_eq!(sidebar.toggle(), SidebarMode::Compact);
    /// sidebar.set_mode(SidebarMode::Hidden);
    /// assert_eq!(sidebar.toggle(), SidebarMode::Compact);
    /// ```
    pub fn toggle(&mut self) -> SidebarMode {
        let next = match self.mode {
            SidebarMode::Expanded => SidebarMode::Compact,
            SidebarMode::Compact => SidebarMode::Expanded,
            SidebarMode::Hidden => self.last_visible_mode,
        };
        self.set_mode(next);
        next
    }

    /// Toggles visibility between `Hidden` and the last visible mode.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let mut sidebar = SidebarState::new(SidebarMode::Compact);
    /// assert_eq!(sidebar.toggle_hidden(), SidebarMode::Hidden);
    /// assert_eq!(sidebar.toggle_hidden(), SidebarMode::Compact);
    /// ```
    pub fn toggle_hidden(&mut self) -> SidebarMode {
        let next = match self.mode {
            SidebarMode::Hidden => self.last_visible_mode,
            SidebarMode::Expanded | SidebarMode::Compact => SidebarMode::Hidden,
        };
        self.set_mode(next);
        next
    }

    /// Applies a new immutable [`SwitcherSnapshot`] from a background worker.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState, SwitcherSnapshot};
    ///
    /// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    /// let mut snap = SwitcherSnapshot::default();
    /// snap.revision = 5;
    /// sidebar.apply_snapshot(snap);
    /// assert_eq!(sidebar.snapshot_revision(), 5);
    /// ```
    pub fn apply_snapshot(&mut self, snapshot: SwitcherSnapshot) {
        tracing::debug!(
            revision = snapshot.revision,
            workspaces = snapshot.workspaces.len(),
            sessions = snapshot.sessions.len(),
            "sidebar snapshot applied"
        );
        self.snapshot = snapshot;
        self.last_error = None;
    }

    /// Applies a single [`SwitcherEvent`] to the sidebar state.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState, SwitcherEvent};
    /// use ourio_workspace::WorkspaceId;
    ///
    /// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    /// let id = WorkspaceId::new("work")?;
    /// sidebar.apply_event(SwitcherEvent::ActiveChanged {
    ///     workspace_id: Some(id.clone()),
    ///     session_name: Some("work-main".to_owned()),
    /// });
    /// assert_eq!(sidebar.active_workspace(), Some(&id));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn apply_event(&mut self, event: SwitcherEvent) {
        match event {
            SwitcherEvent::Snapshot(snapshot) => self.apply_snapshot(snapshot),
            SwitcherEvent::AttentionUpdated {
                workspace_id,
                session_name,
                attention,
            } => {
                if let Some(sess_name) = session_name {
                    for sess in &mut self.snapshot.sessions {
                        if sess.name == sess_name {
                            sess.attention = attention;
                        }
                    }
                    // Re-aggregate attention on every workspace linked to the updated session.
                    for ws in &mut self.snapshot.workspaces {
                        let linked_to_updated = self.snapshot.sessions.iter().any(|s| {
                            s.name == sess_name && session_links_workspace(s, ws)
                        });
                        if linked_to_updated {
                            ws.attention = self
                                .snapshot
                                .sessions
                                .iter()
                                .filter(|s| session_links_workspace(s, ws))
                                .fold(AttentionCounts::default(), |acc, s| {
                                    acc.saturating_add(s.attention)
                                });
                        }
                    }
                    if let Some(ws_id) = workspace_id {
                        for ws in &mut self.snapshot.workspaces {
                            if ws.id == ws_id {
                                let has_linked = self
                                    .snapshot
                                    .sessions
                                    .iter()
                                    .any(|s| session_links_workspace(s, ws));
                                if !has_linked {
                                    ws.attention = attention;
                                }
                            }
                        }
                    }
                } else if let Some(ws_id) = workspace_id {
                    for ws in &mut self.snapshot.workspaces {
                        if ws.id == ws_id {
                            ws.attention = attention;
                        }
                    }
                }
            }
            SwitcherEvent::ActiveChanged {
                workspace_id,
                session_name,
            } => {
                self.snapshot.active_workspace = workspace_id;
                self.snapshot.active_session =
                    session_name.map(|name| sanitize_label(&name));
            }
            SwitcherEvent::DiscoveryError { message } => {
                self.last_error = Some(sanitize_label(&message));
            }
        }
    }

    /// Non-blockingly drains all pending events from `receiver` and applies them in
    /// order, returning the number of events processed.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{
    ///     SidebarMode, SidebarState, SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot,
    /// };
    ///
    /// let (tx, rx) = SwitcherEventChannel::bounded(4)?;
    /// tx.try_send(SwitcherEvent::Snapshot(SwitcherSnapshot::default()))?;
    /// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    /// assert_eq!(sidebar.drain_channel(&rx), 1);
    /// # Ok::<(), ourio_switcher::SwitcherError>(())
    /// ```
    pub fn drain_channel(&mut self, receiver: &SwitcherEventReceiver) -> usize {
        let pending = receiver.drain_pending();
        let count = pending.len();
        for event in pending {
            self.apply_event(event);
        }
        count
    }

    /// Returns the currently active [`WorkspaceId`], if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// assert!(SidebarState::new(SidebarMode::Expanded).active_workspace().is_none());
    /// ```
    #[must_use]
    pub fn active_workspace(&self) -> Option<&WorkspaceId> {
        self.snapshot.active_workspace.as_ref()
    }

    /// Returns the currently active Zellij session name, if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// assert!(SidebarState::new(SidebarMode::Expanded).active_session().is_none());
    /// ```
    #[must_use]
    pub fn active_session(&self) -> Option<&str> {
        self.snapshot.active_session.as_deref()
    }

    /// Updates the highlighted active workspace.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    /// use ourio_workspace::WorkspaceId;
    ///
    /// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    /// let id = WorkspaceId::new("ops")?;
    /// sidebar.set_active_workspace(Some(id.clone()));
    /// assert_eq!(sidebar.active_workspace(), Some(&id));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn set_active_workspace(&mut self, id: Option<WorkspaceId>) {
        self.snapshot.active_workspace = id;
    }

    /// Updates the highlighted active session.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    /// sidebar.set_active_session(Some("ops-main".to_owned()));
    /// assert_eq!(sidebar.active_session(), Some("ops-main"));
    /// ```
    pub fn set_active_session(&mut self, name: Option<String>) {
        self.snapshot.active_session = name.map(|s| sanitize_label(&s));
    }

    /// Returns the latest non-fatal discovery error, if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// assert!(SidebarState::new(SidebarMode::Expanded).last_error().is_none());
    /// ```
    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Returns the revision number of the latest applied snapshot.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// assert_eq!(SidebarState::new(SidebarMode::Expanded).snapshot_revision(), 0);
    /// ```
    #[must_use]
    pub const fn snapshot_revision(&self) -> u64 {
        self.snapshot.revision
    }

    /// Returns a reference to the current [`SwitcherSnapshot`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let sidebar = SidebarState::new(SidebarMode::Expanded);
    /// assert!(sidebar.snapshot().workspaces.is_empty());
    /// ```
    #[must_use]
    pub const fn snapshot(&self) -> &SwitcherSnapshot {
        &self.snapshot
    }

    /// Computes live workspace, session, tab, and attention badge totals.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let summary = SidebarState::new(SidebarMode::Expanded).summary();
    /// assert_eq!(summary.total_attention.total(), 0);
    /// ```
    #[must_use]
    pub fn summary(&self) -> SidebarSummary {
        let mut running_session_count = 0usize;
        let mut exited_session_count = 0usize;
        let mut total_tab_count = 0usize;
        let mut total_attention = AttentionCounts::default();

        for session in &self.snapshot.sessions {
            match session.lifecycle {
                SessionLifecycle::Current | SessionLifecycle::Running => {
                    running_session_count = running_session_count.saturating_add(1);
                }
                SessionLifecycle::Exited => {
                    exited_session_count = exited_session_count.saturating_add(1);
                }
            }
            total_tab_count = total_tab_count.saturating_add(session.tab_count);
            total_attention = total_attention.saturating_add(session.attention);
        }

        // Include workspace-level counts/attention for workspaces not linked to any session.
        for ws in &self.snapshot.workspaces {
            let has_linked_session = self
                .snapshot
                .sessions
                .iter()
                .any(|s| session_links_workspace(s, ws));
            if !has_linked_session {
                total_tab_count = total_tab_count.saturating_add(ws.tab_count);
                total_attention = total_attention.saturating_add(ws.attention);
            }
        }

        SidebarSummary {
            workspace_count: self.snapshot.workspaces.len(),
            session_count: self.snapshot.sessions.len(),
            running_session_count,
            exited_session_count,
            total_tab_count,
            total_attention,
        }
    }

    /// Builds ordered [`SidebarEntry`] view-model rows for rendering.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    ///
    /// let sidebar = SidebarState::new(SidebarMode::Expanded);
    /// assert!(sidebar.entries().is_empty());
    /// ```
    #[must_use]
    pub fn entries(&self) -> Vec<SidebarEntry> {
        self.snapshot
            .workspaces
            .iter()
            .map(|ws| {
                let session_count = self
                    .snapshot
                    .sessions
                    .iter()
                    .filter(|s| {
                        s.lifecycle.is_running() && session_links_workspace(s, ws)
                    })
                    .count();
                let is_active = self.snapshot.active_workspace.as_ref() == Some(&ws.id);
                SidebarEntry {
                    workspace_id: ws.id.clone(),
                    label: ws.display_name.clone(),
                    icon: ws.icon.clone(),
                    accent_color: ws.accent_color.clone(),
                    bound_session: ws.bound_session.clone(),
                    session_count,
                    tab_count: ws.tab_count,
                    attention: ws.attention,
                    is_active,
                }
            })
            .collect()
    }

    /// Returns the unread [`AttentionCounts`] for a specific workspace.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SidebarMode, SidebarState};
    /// use ourio_workspace::WorkspaceId;
    ///
    /// let sidebar = SidebarState::new(SidebarMode::Expanded);
    /// let id = WorkspaceId::new("missing")?;
    /// assert!(!sidebar.attention_for_workspace(&id).has_attention());
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn attention_for_workspace(&self, id: &WorkspaceId) -> AttentionCounts {
        self.snapshot
            .workspaces
            .iter()
            .find(|ws| &ws.id == id)
            .map(|ws| ws.attention)
            .unwrap_or_default()
    }
}

fn session_links_workspace(session: &SessionSnapshot, ws: &WorkspaceSnapshot) -> bool {
    session.workspace_id.as_ref() == Some(&ws.id)
        || ws
            .bound_session
            .as_deref()
            .is_some_and(|b| b == session.name)
}
