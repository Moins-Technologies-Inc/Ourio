//! Workspace overview & deterministic Unicode case-insensitive fuzzy switcher.

use ourio_workspace::WorkspaceId;
use serde::{Deserialize, Serialize};

use crate::error::SwitcherError;
use crate::model::{AttentionCounts, SessionLifecycle, SwitcherSnapshot};
use crate::sanitize::sanitize_label;

/// Keyboard-first navigation commands handled by [`WorkspaceOverview`].
///
/// # Examples
///
/// ```
/// use ourio_switcher::OverviewKey;
///
/// assert_ne!(OverviewKey::MoveUp, OverviewKey::MoveDown);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverviewKey {
    /// Move selection up one row (clamped at 0).
    MoveUp,
    /// Move selection down one row (clamped at last item).
    MoveDown,
    /// Select a specific zero-based row index if in bounds.
    SelectIndex(usize),
    /// Confirm the currently selected workspace or session.
    Confirm,
    /// Cancel/dismiss the overview.
    Cancel,
    /// Jump to the next item that has unread attention badges (wraps around).
    NextAttention,
}

/// Kind of entry displayed in [`WorkspaceOverview`].
///
/// # Examples
///
/// ```
/// use ourio_switcher::{OverviewItemKind, SessionLifecycle};
///
/// let kind = OverviewItemKind::Session {
///     name: "dev".to_owned(),
///     lifecycle: SessionLifecycle::Running,
///     workspace_id: None,
/// };
/// assert!(matches!(kind, OverviewItemKind::Session { .. }));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverviewItemKind {
    /// A configured Ourio workspace.
    Workspace {
        /// Unique workspace identifier.
        id: WorkspaceId,
        /// Optional bound Zellij session name.
        bound_session: Option<String>,
    },
    /// A discovered Zellij session.
    Session {
        /// Canonical session name.
        name: String,
        /// Lifecycle state of the session.
        lifecycle: SessionLifecycle,
        /// Optional linked workspace identifier.
        workspace_id: Option<WorkspaceId>,
    },
}

/// Sanitized, ranked row inside [`WorkspaceOverview`].
///
/// # Examples
///
/// ```
/// use ourio_switcher::{SwitcherSnapshot, WorkspaceOverview};
///
/// let overview = WorkspaceOverview::from_snapshot(&SwitcherSnapshot::default());
/// assert!(overview.filtered_items().is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewItem {
    /// Underlying workspace or session identity.
    pub kind: OverviewItemKind,
    /// Sanitized primary display label.
    pub label: String,
    /// Sanitized secondary description (e.g. session tag or bound session).
    pub subtitle: String,
    /// Number of tabs associated with this item.
    pub tab_count: usize,
    /// Unread attention counters.
    pub attention: AttentionCounts,
    /// Whether this item is currently active.
    pub is_active: bool,
    /// Deterministic fuzzy match score (higher is better).
    pub score: i64,
}

/// Action emitted by [`WorkspaceOverview::handle_key`].
///
/// # Examples
///
/// ```
/// use ourio_switcher::OverviewAction;
///
/// assert_ne!(OverviewAction::None, OverviewAction::Dismissed);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverviewAction {
    /// Switch to the selected workspace.
    SwitchWorkspace(WorkspaceId),
    /// Attach to a running or current Zellij session.
    AttachSession(String),
    /// Resurrect an exited Zellij session.
    ResurrectSession(String),
    /// Overview was cancelled/dismissed.
    Dismissed,
    /// Navigation state updated without triggering an external action.
    None,
}

/// Computes a deterministic Unicode case-insensitive fuzzy match score for `query`
/// against `candidate`.
///
/// Returns `Some(score)` when every character of `query` matches in order inside
/// `candidate` (case-insensitively across Unicode scalars), or `None` when it does
/// not match. Higher scores indicate closer matches (exact > prefix > consecutive /
/// word-boundary > earlier > shorter).
///
/// # Examples
///
/// ```
/// use ourio_switcher::fuzzy_score;
///
/// assert!(fuzzy_score("café", "Café Ops").is_some());
/// assert!(fuzzy_score("xyz", "Café Ops").is_none());
/// assert!(fuzzy_score("work", "Work") > fuzzy_score("work", "Workspace Ops"));
/// ```
#[must_use]
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i64> {
    let q_chars: Vec<char> = query.trim().to_lowercase().chars().collect();
    if q_chars.is_empty() {
        return Some(0);
    }
    let c_chars: Vec<char> = candidate.to_lowercase().chars().collect();
    if q_chars.len() > c_chars.len() {
        return None;
    }

    let mut score: i64 = 0;
    let mut q_idx = 0usize;
    let mut prev_match: Option<usize> = None;

    for (c_idx, &ch) in c_chars.iter().enumerate() {
        let Some(&target) = q_chars.get(q_idx) else {
            break;
        };
        if ch == target {
            score = score.saturating_add(10);
            if c_idx == 0 {
                score = score.saturating_add(25);
            } else if c_chars
                .get(c_idx.saturating_sub(1))
                .is_some_and(|prev| matches!(prev, ' ' | '-' | '_' | '/' | '.'))
            {
                score = score.saturating_add(15);
            }
            if let Some(prev) = prev_match {
                if c_idx == prev.saturating_add(1) {
                    score = score.saturating_add(20);
                } else {
                    let gap =
                        i64::try_from(c_idx.saturating_sub(prev)).unwrap_or(i64::MAX);
                    score = score.saturating_sub(gap);
                }
            } else {
                let lead = i64::try_from(c_idx).unwrap_or(i64::MAX);
                score = score.saturating_sub(lead);
            }
            prev_match = Some(c_idx);
            q_idx = q_idx.saturating_add(1);
        }
    }

    if q_idx != q_chars.len() {
        return None;
    }

    // Exact match and prefix bonuses + slight preference for shorter candidates.
    if q_chars == c_chars {
        score = score.saturating_add(100);
    } else if c_chars.starts_with(&q_chars) {
        score = score.saturating_add(40);
    }
    let excess = i64::try_from(c_chars.len().saturating_sub(q_chars.len())).unwrap_or(0);
    score = score.saturating_sub(excess);
    Some(score)
}

/// Keyboard-first workspace and session overview with deterministic fuzzy filtering.
///
/// # Examples
///
/// ```
/// use ourio_switcher::{OverviewAction, OverviewKey, SwitcherSnapshot, WorkspaceOverview};
///
/// let mut overview = WorkspaceOverview::from_snapshot(&SwitcherSnapshot::default());
/// assert_eq!(overview.handle_key(OverviewKey::Cancel), OverviewAction::Dismissed);
/// ```
#[derive(Debug, Clone, Default)]
pub struct WorkspaceOverview {
    all_items: Vec<OverviewItem>,
    filtered: Vec<OverviewItem>,
    filter_query: String,
    selected: Option<usize>,
}

impl WorkspaceOverview {
    /// Constructs a [`WorkspaceOverview`] from a [`SwitcherSnapshot`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SwitcherSnapshot, WorkspaceOverview};
    ///
    /// let overview = WorkspaceOverview::from_snapshot(&SwitcherSnapshot::default());
    /// assert_eq!(overview.selected_index(), None);
    /// ```
    #[must_use]
    pub fn from_snapshot(snapshot: &SwitcherSnapshot) -> Self {
        let mut overview = Self::default();
        overview.update_snapshot(snapshot);
        overview
    }

    /// Replaces the backing items from a fresh [`SwitcherSnapshot`] and re-applies
    /// the current filter query.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SwitcherSnapshot, WorkspaceOverview};
    ///
    /// let mut overview = WorkspaceOverview::default();
    /// overview.update_snapshot(&SwitcherSnapshot::default());
    /// assert!(overview.filtered_items().is_empty());
    /// ```
    pub fn update_snapshot(&mut self, snapshot: &SwitcherSnapshot) {
        let prev_kind = self.selected_item().map(|item| item.kind.clone());
        let mut items =
            Vec::with_capacity(snapshot.workspaces.len() + snapshot.sessions.len());

        for ws in &snapshot.workspaces {
            let is_active = snapshot.active_workspace.as_ref() == Some(&ws.id);
            let subtitle = ws
                .bound_session
                .as_deref()
                .map(|s| format!("workspace · session {s}"))
                .unwrap_or_else(|| "workspace".to_owned());
            items.push(OverviewItem {
                kind: OverviewItemKind::Workspace {
                    id: ws.id.clone(),
                    bound_session: ws.bound_session.clone(),
                },
                label: sanitize_label(&ws.display_name),
                subtitle: sanitize_label(&subtitle),
                tab_count: ws.tab_count,
                attention: ws.attention,
                is_active,
                score: 0,
            });
        }

        for sess in &snapshot.sessions {
            let is_active = snapshot.active_session.as_deref()
                == Some(sess.name.as_str())
                || sess.lifecycle == SessionLifecycle::Current;
            let subtitle = if sess.tab_labels.is_empty() {
                format!("session {}", sess.lifecycle.tag())
            } else {
                format!(
                    "session {} · {}",
                    sess.lifecycle.tag(),
                    sess.tab_labels.join(", ")
                )
            };
            items.push(OverviewItem {
                kind: OverviewItemKind::Session {
                    name: sess.name.clone(),
                    lifecycle: sess.lifecycle,
                    workspace_id: sess.workspace_id.clone(),
                },
                label: sanitize_label(&sess.display_label),
                subtitle: sanitize_label(&subtitle),
                tab_count: sess.tab_count,
                attention: sess.attention,
                is_active,
                score: 0,
            });
        }

        self.all_items = items;
        self.rebuild_filtered(SelectionPolicy::PreserveKind(prev_kind));
    }

    /// Returns the active filter query string.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::WorkspaceOverview;
    ///
    /// let mut overview = WorkspaceOverview::default();
    /// overview.set_filter_query("ops");
    /// assert_eq!(overview.filter_query(), "ops");
    /// ```
    #[must_use]
    pub fn filter_query(&self) -> &str {
        &self.filter_query
    }

    /// Sets the fuzzy filter query, sanitizing control characters and re-ranking items.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::WorkspaceOverview;
    ///
    /// let mut overview = WorkspaceOverview::default();
    /// overview.set_filter_query("\x1b[31mdev\x1b[0m");
    /// assert_eq!(overview.filter_query(), "dev");
    /// ```
    pub fn set_filter_query(&mut self, query: impl Into<String>) {
        self.filter_query = sanitize_label(&query.into());
        self.rebuild_filtered(SelectionPolicy::ResetToFirst);
    }

    /// Clears the active filter query and restores the full item list.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::WorkspaceOverview;
    ///
    /// let mut overview = WorkspaceOverview::default();
    /// overview.set_filter_query("abc");
    /// overview.clear_filter();
    /// assert_eq!(overview.filter_query(), "");
    /// ```
    pub fn clear_filter(&mut self) {
        self.filter_query.clear();
        self.rebuild_filtered(SelectionPolicy::ResetToFirst);
    }

    /// Returns the currently filtered and ranked [`OverviewItem`] slice.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::WorkspaceOverview;
    ///
    /// assert!(WorkspaceOverview::default().filtered_items().is_empty());
    /// ```
    #[must_use]
    pub fn filtered_items(&self) -> &[OverviewItem] {
        &self.filtered
    }

    /// Returns the zero-based selected index within [`Self::filtered_items`], if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::WorkspaceOverview;
    ///
    /// assert_eq!(WorkspaceOverview::default().selected_index(), None);
    /// ```
    #[must_use]
    pub const fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Returns the currently selected [`OverviewItem`], if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::WorkspaceOverview;
    ///
    /// assert!(WorkspaceOverview::default().selected_item().is_none());
    /// ```
    #[must_use]
    pub fn selected_item(&self) -> Option<&OverviewItem> {
        self.selected.and_then(|idx| self.filtered.get(idx))
    }

    /// Selects a specific row index with explicit bounds checking.
    ///
    /// # Errors
    ///
    /// Returns [`SwitcherError::IndexOutOfBounds`] when `index >= filtered_items().len()`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{SwitcherError, WorkspaceOverview};
    ///
    /// let mut overview = WorkspaceOverview::default();
    /// assert_eq!(
    ///     overview.select_index(0),
    ///     Err(SwitcherError::IndexOutOfBounds { index: 0, len: 0 })
    /// );
    /// ```
    pub fn select_index(&mut self, index: usize) -> Result<(), SwitcherError> {
        if index >= self.filtered.len() {
            return Err(SwitcherError::IndexOutOfBounds {
                index,
                len: self.filtered.len(),
            });
        }
        self.selected = Some(index);
        Ok(())
    }

    /// Processes a single [`OverviewKey`] and returns the resulting [`OverviewAction`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_switcher::{OverviewAction, OverviewKey, WorkspaceOverview};
    ///
    /// let mut overview = WorkspaceOverview::default();
    /// assert_eq!(overview.handle_key(OverviewKey::MoveDown), OverviewAction::None);
    /// assert_eq!(overview.handle_key(OverviewKey::Cancel), OverviewAction::Dismissed);
    /// ```
    pub fn handle_key(&mut self, key: OverviewKey) -> OverviewAction {
        match key {
            OverviewKey::MoveUp => {
                if let Some(idx) = self.selected {
                    self.selected = Some(idx.saturating_sub(1));
                }
                OverviewAction::None
            }
            OverviewKey::MoveDown => {
                if !self.filtered.is_empty() {
                    let last = self.filtered.len().saturating_sub(1);
                    let next = self
                        .selected
                        .map_or(0, |idx| idx.saturating_add(1).min(last));
                    self.selected = Some(next);
                }
                OverviewAction::None
            }
            OverviewKey::SelectIndex(idx) => {
                if idx < self.filtered.len() {
                    self.selected = Some(idx);
                }
                OverviewAction::None
            }
            OverviewKey::NextAttention => {
                self.select_next_attention();
                OverviewAction::None
            }
            OverviewKey::Confirm => self.confirm_current(),
            OverviewKey::Cancel => OverviewAction::Dismissed,
        }
    }

    fn select_next_attention(&mut self) {
        let len = self.filtered.len();
        if len == 0 {
            return;
        }
        let start = self.selected.map_or(0, |idx| idx.saturating_add(1) % len);
        for offset in 0..len {
            let candidate = (start.saturating_add(offset)) % len;
            if self
                .filtered
                .get(candidate)
                .is_some_and(|item| item.attention.has_attention())
            {
                self.selected = Some(candidate);
                return;
            }
        }
    }

    fn confirm_current(&self) -> OverviewAction {
        let Some(item) = self.selected_item() else {
            return OverviewAction::None;
        };
        match &item.kind {
            OverviewItemKind::Workspace { id, .. } => {
                OverviewAction::SwitchWorkspace(id.clone())
            }
            OverviewItemKind::Session {
                name,
                lifecycle: SessionLifecycle::Exited,
                ..
            } => OverviewAction::ResurrectSession(name.clone()),
            OverviewItemKind::Session { name, .. } => {
                OverviewAction::AttachSession(name.clone())
            }
        }
    }

    fn rebuild_filtered(&mut self, policy: SelectionPolicy) {
        let query = self.filter_query.trim();
        if query.is_empty() {
            self.filtered = self.all_items.clone();
        } else {
            let mut scored: Vec<(i64, usize, OverviewItem)> = self
                .all_items
                .iter()
                .enumerate()
                .filter_map(|(orig_idx, item)| {
                    let label_score = fuzzy_score(query, &item.label);
                    let searchable = searchable_subtitle(item);
                    let sub_score = if searchable.is_empty() {
                        None
                    } else {
                        fuzzy_score(query, searchable).map(|s| s.saturating_sub(15))
                    };
                    let best = match (label_score, sub_score) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    }?;
                    let mut cloned = item.clone();
                    cloned.score = best;
                    Some((best, orig_idx, cloned))
                })
                .collect();

            // Deterministic ordering: highest score first, then original order.
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            self.filtered = scored.into_iter().map(|(_, _, item)| item).collect();
        }

        self.selected = if self.filtered.is_empty() {
            None
        } else {
            match policy {
                SelectionPolicy::ResetToFirst => Some(0),
                SelectionPolicy::PreserveKind(prev_kind) => {
                    if let Some(kind) = prev_kind
                        && let Some(pos) = self
                            .filtered
                            .iter()
                            .position(|item| same_item_identity(&item.kind, &kind))
                    {
                        Some(pos)
                    } else {
                        let last = self.filtered.len().saturating_sub(1);
                        Some(self.selected.map_or(0, |idx| idx.min(last)))
                    }
                }
            }
        };
    }
}

enum SelectionPolicy {
    ResetToFirst,
    PreserveKind(Option<OverviewItemKind>),
}

fn same_item_identity(a: &OverviewItemKind, b: &OverviewItemKind) -> bool {
    match (a, b) {
        (
            OverviewItemKind::Workspace { id: a_id, .. },
            OverviewItemKind::Workspace { id: b_id, .. },
        ) => a_id == b_id,
        (
            OverviewItemKind::Session { name: a_name, .. },
            OverviewItemKind::Session { name: b_name, .. },
        ) => a_name == b_name,
        _ => false,
    }
}

fn searchable_subtitle(item: &OverviewItem) -> &str {
    match &item.kind {
        OverviewItemKind::Workspace { .. } => item
            .subtitle
            .strip_prefix("workspace · session ")
            .unwrap_or_else(|| {
                item.subtitle
                    .strip_prefix("workspace")
                    .unwrap_or(&item.subtitle)
            }),
        OverviewItemKind::Session { .. } => item
            .subtitle
            .strip_prefix("session ")
            .unwrap_or(&item.subtitle),
    }
}
