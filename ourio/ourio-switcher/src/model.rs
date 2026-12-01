//! Immutable snapshot and attention models shared across sidebar, overview, and
//! picker workflows.

use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
use serde::{Deserialize, Serialize};

use crate::sanitize::sanitize_label;

/// Unread attention counters surfaced as badges on workspaces and sessions.
///
/// # Examples
///
/// ```
/// use ourio_switcher::AttentionCounts;
///
/// let counts = AttentionCounts {
///     unread_bell: 2,
///     active_progress: 1,
///     error_count: 1,
/// };
/// assert!(counts.has_attention());
/// assert_eq!(counts.total(), 4);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttentionCounts {
    /// Number of unread terminal bell notifications.
    pub unread_bell: u32,
    /// Number of active OSC 9;4 or background progress indicators.
    pub active_progress: u32,
    /// Number of failed command or error indicators.
    pub error_count: u32,
}

impl AttentionCounts {
    /// Returns the saturating sum of all attention counters.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::AttentionCounts;
    ///
    /// let counts = AttentionCounts { unread_bell: 1, active_progress: 2, error_count: 3 };
    /// assert_eq!(counts.total(), 6);
    /// ```
    #[must_use]
    pub const fn total(&self) -> u32 {
        self.unread_bell
            .saturating_add(self.active_progress)
            .saturating_add(self.error_count)
    }

    /// Returns `true` when any attention counter is non-zero.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::AttentionCounts;
    ///
    /// assert!(!AttentionCounts::default().has_attention());
    /// ```
    #[must_use]
    pub const fn has_attention(&self) -> bool {
        self.unread_bell > 0 || self.active_progress > 0 || self.error_count > 0
    }

    /// Returns the component-wise saturating sum of two [`AttentionCounts`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::AttentionCounts;
    ///
    /// let a = AttentionCounts { unread_bell: 1, active_progress: 0, error_count: 2 };
    /// let b = AttentionCounts { unread_bell: 2, active_progress: 1, error_count: 0 };
    /// assert_eq!(a.saturating_add(b).total(), 6);
    /// ```
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self {
            unread_bell: self.unread_bell.saturating_add(other.unread_bell),
            active_progress: self.active_progress.saturating_add(other.active_progress),
            error_count: self.error_count.saturating_add(other.error_count),
        }
    }
}

/// Lifecycle state of a discovered Zellij session.
///
/// # Examples
///
/// ```
/// use ourio_switcher::SessionLifecycle;
///
/// assert_ne!(SessionLifecycle::Running, SessionLifecycle::Exited);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionLifecycle {
    /// Active session currently attached in this client.
    Current,
    /// Active session running in the background.
    Running,
    /// Exited session that can be resurrected on attach.
    Exited,
}

impl SessionLifecycle {
    /// Returns `true` when the session is live (`Current` or `Running`).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SessionLifecycle;
    ///
    /// assert!(SessionLifecycle::Current.is_running());
    /// assert!(!SessionLifecycle::Exited.is_running());
    /// ```
    #[must_use]
    pub const fn is_running(self) -> bool {
        matches!(self, Self::Current | Self::Running)
    }

    /// Returns a static display tag for plain-text rendering.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::SessionLifecycle;
    ///
    /// assert_eq!(SessionLifecycle::Exited.tag(), "[exited]");
    /// ```
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Current => "[current]",
            Self::Running => "[running]",
            Self::Exited => "[exited]",
        }
    }
}

/// Sanitized snapshot of a single Zellij session and its tabs.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{AttentionCounts, SessionLifecycle, SessionSnapshot};
///
/// let snap = SessionSnapshot::new(
///     "work-main",
///     SessionLifecycle::Running,
///     vec!["editor".to_owned(), "logs".to_owned()],
///     None,
///     AttentionCounts::default(),
/// );
/// assert_eq!(snap.tab_count, 2);
/// assert_eq!(snap.display_label, "work-main");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// Canonical session identifier.
    pub name: String,
    /// Sanitized display label safe for rendering.
    pub display_label: String,
    /// Current lifecycle state.
    pub lifecycle: SessionLifecycle,
    /// Number of open tabs in this session.
    pub tab_count: usize,
    /// Sanitized tab labels.
    pub tab_labels: Vec<String>,
    /// Optional workspace associated with this session.
    pub workspace_id: Option<WorkspaceId>,
    /// Unread attention counters for this session.
    pub attention: AttentionCounts,
}

impl SessionSnapshot {
    /// Constructs a [`SessionSnapshot`], sanitizing all display and tab labels.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{AttentionCounts, SessionLifecycle, SessionSnapshot};
    ///
    /// let snap = SessionSnapshot::new(
    ///     "dev",
    ///     SessionLifecycle::Current,
    ///     vec!["\x1b[31mterm\x1b[0m".to_owned()],
    ///     None,
    ///     AttentionCounts::default(),
    /// );
    /// assert_eq!(snap.tab_labels, vec!["term".to_owned()]);
    /// ```
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        lifecycle: SessionLifecycle,
        tab_labels: Vec<String>,
        workspace_id: Option<WorkspaceId>,
        attention: AttentionCounts,
    ) -> Self {
        let raw_name = name.into();
        let display_label = sanitize_label(&raw_name);
        let sanitized_tabs: Vec<String> =
            tab_labels.iter().map(|t| sanitize_label(t)).collect();
        let tab_count = sanitized_tabs.len();
        Self {
            name: raw_name,
            display_label,
            lifecycle,
            tab_count,
            tab_labels: sanitized_tabs,
            workspace_id,
            attention,
        }
    }
}

/// Sanitized snapshot of a single workspace for UI rendering.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{AttentionCounts, WorkspaceSnapshot};
/// use ourio_workspace::WorkspaceId;
///
/// let snap = WorkspaceSnapshot::new(
///     WorkspaceId::new("work")?,
///     "Work Main",
///     Some("briefcase"),
///     Some("#3b82f6".to_owned()),
///     Some("work-main".to_owned()),
///     3,
///     AttentionCounts::default(),
/// );
/// assert_eq!(snap.display_name, "Work Main");
/// # Ok::<(), ourio_workspace::WorkspaceError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    /// Unique workspace identifier.
    pub id: WorkspaceId,
    /// Sanitized display name.
    pub display_name: String,
    /// Optional sanitized icon identifier or glyph.
    pub icon: Option<String>,
    /// Optional hex accent color.
    pub accent_color: Option<String>,
    /// Optional bound Zellij session name.
    pub bound_session: Option<String>,
    /// Number of tabs currently open in this workspace.
    pub tab_count: usize,
    /// Aggregated unread attention counters for this workspace.
    pub attention: AttentionCounts,
}

impl WorkspaceSnapshot {
    /// Constructs a [`WorkspaceSnapshot`] while sanitizing display text fields.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{AttentionCounts, WorkspaceSnapshot};
    /// use ourio_workspace::WorkspaceId;
    ///
    /// let snap = WorkspaceSnapshot::new(
    ///     WorkspaceId::new("ops")?,
    ///     "\x1b[32mOps\x1b[0m",
    ///     None,
    ///     None,
    ///     None,
    ///     0,
    ///     AttentionCounts::default(),
    /// );
    /// assert_eq!(snap.display_name, "Ops");
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn new(
        id: WorkspaceId,
        display_name: impl AsRef<str>,
        icon: Option<&str>,
        accent_color: Option<String>,
        bound_session: Option<String>,
        tab_count: usize,
        attention: AttentionCounts,
    ) -> Self {
        Self {
            id,
            display_name: sanitize_label(display_name.as_ref()),
            icon: icon.map(sanitize_label),
            accent_color: accent_color.map(|c| sanitize_label(&c)),
            bound_session: bound_session.map(|s| sanitize_label(&s)),
            tab_count,
            attention,
        }
    }

    /// Builds a [`WorkspaceSnapshot`] from an [`ourio_workspace::Workspace`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{AttentionCounts, WorkspaceSnapshot};
    /// use ourio_workspace::{Workspace, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("dev")?, "Dev")?;
    /// let snap = WorkspaceSnapshot::from_workspace(&ws, 2, AttentionCounts::default());
    /// assert_eq!(snap.display_name, "Dev");
    /// assert_eq!(snap.tab_count, 2);
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn from_workspace(
        workspace: &Workspace,
        tab_count: usize,
        attention: AttentionCounts,
    ) -> Self {
        Self::new(
            workspace.id().clone(),
            workspace.name(),
            workspace.appearance().icon.as_deref(),
            workspace.appearance().accent_color.clone(),
            workspace.layout().zellij_session.clone(),
            tab_count,
            attention,
        )
    }
}

/// Complete immutable snapshot delivered from background discovery to the UI.
///
/// # Examples
///
/// ```
/// use ourio_switcher::SwitcherSnapshot;
/// use ourio_workspace::WorkspaceRegistry;
///
/// let snap = SwitcherSnapshot::from_registry(1, &WorkspaceRegistry::new(), vec![], None, None);
/// assert_eq!(snap.revision, 1);
/// assert!(snap.workspaces.is_empty());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherSnapshot {
    /// Monotonically increasing snapshot revision number.
    pub revision: u64,
    /// Ordered workspace snapshots.
    pub workspaces: Vec<WorkspaceSnapshot>,
    /// Discovered Zellij session snapshots.
    pub sessions: Vec<SessionSnapshot>,
    /// Currently active workspace identifier, if any.
    pub active_workspace: Option<WorkspaceId>,
    /// Currently active Zellij session name, if any.
    pub active_session: Option<String>,
}

impl SwitcherSnapshot {
    /// Builds a [`SwitcherSnapshot`] from a [`WorkspaceRegistry`] and discovered
    /// [`SessionSnapshot`]s, aggregating session tab counts and attention badges onto
    /// matching workspaces.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{AttentionCounts, SessionLifecycle, SessionSnapshot, SwitcherSnapshot};
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let id = WorkspaceId::new("work")?;
    /// reg.create(Workspace::new(id.clone(), "Work")?)?;
    /// let sessions = vec![SessionSnapshot::new(
    ///     "work-main",
    ///     SessionLifecycle::Current,
    ///     vec!["shell".to_owned()],
    ///     Some(id.clone()),
    ///     AttentionCounts { unread_bell: 1, active_progress: 0, error_count: 0 },
    /// )];
    /// let snap = SwitcherSnapshot::from_registry(1, &reg, sessions, Some(id), Some("work-main".to_owned()));
    /// assert_eq!(snap.workspaces[0].tab_count, 1);
    /// assert_eq!(snap.workspaces[0].attention.unread_bell, 1);
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn from_registry(
        revision: u64,
        registry: &WorkspaceRegistry,
        sessions: Vec<SessionSnapshot>,
        active_workspace: Option<WorkspaceId>,
        active_session: Option<String>,
    ) -> Self {
        let workspaces = registry
            .list()
            .iter()
            .map(|ws| {
                let mut tab_count = 0usize;
                let mut attention = AttentionCounts::default();
                let bound = ws.layout().zellij_session.as_deref();

                for session in &sessions {
                    let matches_id = session.workspace_id.as_ref() == Some(ws.id());
                    let matches_bound = bound.is_some_and(|b| b == session.name);
                    if matches_id || matches_bound {
                        tab_count = tab_count.saturating_add(session.tab_count);
                        attention = attention.saturating_add(session.attention);
                    }
                }
                WorkspaceSnapshot::from_workspace(ws, tab_count, attention)
            })
            .collect();

        Self {
            revision,
            workspaces,
            sessions,
            active_workspace,
            active_session: active_session.map(|s| sanitize_label(&s)),
        }
    }
}
