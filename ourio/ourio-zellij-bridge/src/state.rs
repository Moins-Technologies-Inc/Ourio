//! Synchronized native Ourio snapshot of Zellij sessions, tabs, panes, focus,
//! titles, and attention badges.

use std::collections::BTreeMap;

use crate::error::BridgeError;
use crate::protocol::{
    AttentionKind, BridgeEvent, BridgeEventEnvelope, SessionLifecycleState, parse_bridge_event,
    validate_and_sanitize_envelope,
};

/// Maximum number of Zellij sessions tracked simultaneously in [`BridgeState`].
pub const MAX_TRACKED_SESSIONS: usize = 64;

/// Maximum number of tabs tracked per session in [`BridgeState`].
pub const MAX_TABS_PER_SESSION: usize = 256;

/// Maximum number of panes tracked per tab in [`BridgeState`].
pub const MAX_PANES_PER_TAB: usize = 512;

/// Synchronized snapshot of a single Zellij pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneSnapshot {
    /// Validated Zellij pane identifier (`terminal_<id>` or `plugin_<id>`).
    pub id: String,
    /// Sanitized pane title.
    pub title: String,
    /// Whether this pane hosts a plugin.
    pub is_plugin: bool,
    /// Whether this pane currently holds focus.
    pub is_focused: bool,
    /// Whether this pane is floating.
    pub is_floating: bool,
    /// Whether the pane's process has exited.
    pub exited: bool,
    /// Whether this pane currently has an active attention badge.
    pub attention: bool,
}

/// Synchronized snapshot of a single Zellij tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSnapshot {
    /// Stable Zellij tab identifier.
    pub id: u32,
    /// Zero-based visual tab position.
    pub position: usize,
    /// Sanitized tab title.
    pub title: String,
    /// Whether this tab is currently active.
    pub active: bool,
    /// Whether this tab currently has an active attention badge.
    pub attention: bool,
    /// Kind of attention badge currently active on this tab, if any.
    pub attention_kind: Option<AttentionKind>,
    /// Panes belonging to this tab keyed by pane ID.
    pub panes: BTreeMap<String, PaneSnapshot>,
}

/// Synchronized snapshot of a single Zellij session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    /// Validated Zellij session name.
    pub name: String,
    /// Last observed lifecycle state for the session.
    pub lifecycle: SessionLifecycleState,
    /// Highest processed event sequence number.
    pub last_seq: u64,
    /// Tabs belonging to this session keyed by stable tab ID.
    pub tabs: BTreeMap<u32, TabSnapshot>,
    /// Currently active tab ID, if known.
    pub active_tab_id: Option<u32>,
    /// Currently focused pane ID, if known.
    pub focused_pane_id: Option<String>,
}

/// Maintains the live synchronized native Ourio state derived from incoming
/// `ourio.zellij.bridge.v1` events.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::{BridgeState, SessionLifecycleState};
///
/// let mut state = BridgeState::new();
/// let raw = br#"{"schema":"ourio.zellij.bridge.v1","session":"work-1","seq":1,"event":{"type":"session_lifecycle","state":"started"}}"#;
/// let snap = state.apply_raw_event(raw)?;
/// assert_eq!(snap.lifecycle, SessionLifecycleState::Started);
/// # Ok::<(), ourio_zellij_bridge::BridgeError>(())
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BridgeState {
    sessions: BTreeMap<String, SessionSnapshot>,
    active_session: Option<String>,
}

impl BridgeState {
    /// Creates an empty bridge state store.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            sessions: BTreeMap::new(),
            active_session: None,
        }
    }

    /// Parses a raw `ourio.zellij.bridge.v1` JSON payload and applies it to
    /// the synchronized state.
    ///
    /// # Errors
    ///
    /// Returns any validation, decoding, or capacity [`BridgeError`] from
    /// [`parse_bridge_event`] or [`Self::apply_event`].
    pub fn apply_raw_event(&mut self, raw: &[u8]) -> Result<&SessionSnapshot, BridgeError> {
        let envelope = parse_bridge_event(raw)?;
        self.apply_event(envelope)
    }

    /// Validates, sanitizes, and applies a [`BridgeEventEnvelope`] to the
    /// synchronized snapshot and returns the updated [`SessionSnapshot`].
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::InvalidSchema`], [`BridgeError::InvalidSessionName`],
    /// [`BridgeError::InvalidPaneId`], or [`BridgeError::CapacityExceeded`] if
    /// the envelope fails validation or exceeds bounded state limits.
    pub fn apply_event(
        &mut self,
        envelope: BridgeEventEnvelope,
    ) -> Result<&SessionSnapshot, BridgeError> {
        let envelope = validate_and_sanitize_envelope(envelope)?;
        let session_name = envelope.session;
        let seq = envelope.seq;

        let is_stale = self
            .sessions
            .get(&session_name)
            .is_some_and(|existing| existing.last_seq > 0 && seq > 0 && seq <= existing.last_seq);
        if is_stale {
            tracing::debug!(
                session = %session_name,
                seq,
                "ignoring stale Zellij bridge event"
            );
        } else {
            if !self.sessions.contains_key(&session_name)
                && self.sessions.len() >= MAX_TRACKED_SESSIONS
            {
                return Err(BridgeError::CapacityExceeded {
                    resource: "sessions",
                    max: MAX_TRACKED_SESSIONS,
                });
            }
            check_event_capacity(self.sessions.get(&session_name), &envelope.event)?;

            tracing::debug!(
                session = %session_name,
                seq,
                "applying Zellij bridge event"
            );

            let mut exited_session = false;
            {
                let entry = self
                    .sessions
                    .entry(session_name.clone())
                    .or_insert_with(|| SessionSnapshot {
                        name: session_name.clone(),
                        lifecycle: SessionLifecycleState::Started,
                        last_seq: 0,
                        tabs: BTreeMap::new(),
                        active_tab_id: None,
                        focused_pane_id: None,
                    });

                if seq > entry.last_seq {
                    entry.last_seq = seq;
                }

                match envelope.event {
                    BridgeEvent::TabUpdate { tabs } => {
                        let mut updated = BTreeMap::new();
                        entry.active_tab_id = None;
                        for tab in tabs {
                            let prev = entry.tabs.remove(&tab.id);
                            let (prev_panes, prev_kind) = match prev {
                                Some(old) => (old.panes, old.attention_kind),
                                None => (BTreeMap::new(), None),
                            };
                            if tab.active {
                                entry.active_tab_id = Some(tab.id);
                            }
                            updated.insert(
                                tab.id,
                                TabSnapshot {
                                    id: tab.id,
                                    position: tab.position,
                                    title: tab.name,
                                    active: tab.active,
                                    attention: tab.attention,
                                    attention_kind: if tab.attention { prev_kind } else { None },
                                    panes: prev_panes,
                                },
                            );
                        }
                        entry.tabs = updated;
                        recompute_focused_pane_id(entry);
                        if self.active_session.is_none() {
                            self.active_session = Some(session_name.clone());
                        }
                    }
                    BridgeEvent::PaneUpdate { tab_id, panes } => {
                        let tab = entry.tabs.entry(tab_id).or_insert_with(|| TabSnapshot {
                            id: tab_id,
                            position: 0,
                            title: String::new(),
                            active: entry.active_tab_id == Some(tab_id),
                            attention: false,
                            attention_kind: None,
                            panes: BTreeMap::new(),
                        });
                        let mut updated_panes = BTreeMap::new();
                        for pane in panes {
                            let prev_attention = tab
                                .panes
                                .get(&pane.id)
                                .map(|p| p.attention)
                                .unwrap_or(false);
                            updated_panes.insert(
                                pane.id.clone(),
                                PaneSnapshot {
                                    id: pane.id,
                                    title: pane.title,
                                    is_plugin: pane.is_plugin,
                                    is_focused: pane.is_focused,
                                    is_floating: pane.is_floating,
                                    exited: pane.exited,
                                    attention: prev_attention,
                                },
                            );
                        }
                        tab.panes = updated_panes;
                        recompute_focused_pane_id(entry);
                    }
                    BridgeEvent::FocusChanged { tab_id, pane_id } => {
                        entry.active_tab_id = Some(tab_id);
                        entry.focused_pane_id = pane_id.clone();
                        for tab in entry.tabs.values_mut() {
                            tab.active = tab.id == tab_id;
                            for pane in tab.panes.values_mut() {
                                pane.is_focused = tab.id == tab_id
                                    && pane_id.as_deref() == Some(pane.id.as_str());
                            }
                        }
                        self.active_session = Some(session_name.clone());
                    }
                    BridgeEvent::TitleChanged {
                        tab_id,
                        pane_id,
                        title,
                    } => {
                        let tab = entry.tabs.entry(tab_id).or_insert_with(|| TabSnapshot {
                            id: tab_id,
                            position: 0,
                            title: String::new(),
                            active: entry.active_tab_id == Some(tab_id),
                            attention: false,
                            attention_kind: None,
                            panes: BTreeMap::new(),
                        });
                        match pane_id {
                            Some(pid) => {
                                let pane =
                                    tab.panes
                                        .entry(pid.clone())
                                        .or_insert_with(|| PaneSnapshot {
                                            id: pid,
                                            title: String::new(),
                                            is_plugin: false,
                                            is_focused: false,
                                            is_floating: false,
                                            exited: false,
                                            attention: false,
                                        });
                                pane.title = title;
                            }
                            None => {
                                tab.title = title;
                            }
                        }
                    }
                    BridgeEvent::Attention {
                        tab_id,
                        pane_id,
                        kind,
                        active,
                    } => {
                        let tab = entry.tabs.entry(tab_id).or_insert_with(|| TabSnapshot {
                            id: tab_id,
                            position: 0,
                            title: String::new(),
                            active: entry.active_tab_id == Some(tab_id),
                            attention: false,
                            attention_kind: None,
                            panes: BTreeMap::new(),
                        });
                        if let Some(pid) = pane_id {
                            let pane =
                                tab.panes
                                    .entry(pid.clone())
                                    .or_insert_with(|| PaneSnapshot {
                                        id: pid,
                                        title: String::new(),
                                        is_plugin: false,
                                        is_focused: false,
                                        is_floating: false,
                                        exited: false,
                                        attention: false,
                                    });
                            pane.attention = active;
                        }
                        if active {
                            tab.attention = true;
                            tab.attention_kind = Some(kind);
                        } else {
                            let any_pane_attention = tab.panes.values().any(|p| p.attention);
                            tab.attention = any_pane_attention;
                            if !any_pane_attention {
                                tab.attention_kind = None;
                            }
                        }
                    }
                    BridgeEvent::SessionLifecycle { state } => {
                        entry.lifecycle = state;
                        match state {
                            SessionLifecycleState::Started | SessionLifecycleState::Attached => {
                                self.active_session = Some(session_name.clone());
                            }
                            SessionLifecycleState::Detached => {}
                            SessionLifecycleState::Exited => {
                                exited_session = true;
                            }
                        }
                    }
                }
            }

            if exited_session && self.active_session.as_deref() == Some(session_name.as_str()) {
                self.active_session = self
                    .sessions
                    .values()
                    .find(|s| {
                        s.name != session_name && s.lifecycle != SessionLifecycleState::Exited
                    })
                    .map(|s| s.name.clone());
            }
        }

        let Some(snapshot) = self.sessions.get(&session_name) else {
            return Err(BridgeError::InvalidSessionName {
                reason: "session snapshot missing after update",
            });
        };
        Ok(snapshot)
    }

    /// Returns the snapshot for a specific session, if tracked.
    #[must_use]
    pub fn session(&self, name: &str) -> Option<&SessionSnapshot> {
        self.sessions.get(name)
    }

    /// Iterates over all tracked session snapshots in deterministic name order.
    pub fn sessions(&self) -> impl Iterator<Item = &SessionSnapshot> {
        self.sessions.values()
    }

    /// Returns the most recently active session snapshot, if any.
    #[must_use]
    pub fn active_session(&self) -> Option<&SessionSnapshot> {
        self.active_session
            .as_deref()
            .and_then(|name| self.sessions.get(name))
    }

    /// Removes a session from the state store, returning its last snapshot.
    pub fn remove_session(&mut self, name: &str) -> Option<SessionSnapshot> {
        if self.active_session.as_deref() == Some(name) {
            self.active_session = None;
        }
        self.sessions.remove(name)
    }

    /// Counts the total number of tabs across all tracked sessions with an
    /// active attention badge.
    #[must_use]
    pub fn total_attention_count(&self) -> usize {
        self.sessions
            .values()
            .flat_map(|s| s.tabs.values())
            .filter(|t| t.attention)
            .count()
    }
}

fn recompute_focused_pane_id(entry: &mut SessionSnapshot) {
    entry.focused_pane_id = entry
        .active_tab_id
        .and_then(|tab_id| entry.tabs.get(&tab_id))
        .and_then(|tab| {
            tab.panes
                .values()
                .find(|pane| pane.is_focused)
                .map(|pane| pane.id.clone())
        });
}

fn check_event_capacity(
    existing: Option<&SessionSnapshot>,
    event: &BridgeEvent,
) -> Result<(), BridgeError> {
    match event {
        BridgeEvent::TabUpdate { tabs } => {
            if tabs.len() > MAX_TABS_PER_SESSION {
                return Err(BridgeError::CapacityExceeded {
                    resource: "tabs",
                    max: MAX_TABS_PER_SESSION,
                });
            }
        }
        BridgeEvent::PaneUpdate { tab_id, panes } => {
            if panes.len() > MAX_PANES_PER_TAB {
                return Err(BridgeError::CapacityExceeded {
                    resource: "panes",
                    max: MAX_PANES_PER_TAB,
                });
            }
            if existing.is_some_and(|s| {
                !s.tabs.contains_key(tab_id) && s.tabs.len() >= MAX_TABS_PER_SESSION
            }) {
                return Err(BridgeError::CapacityExceeded {
                    resource: "tabs",
                    max: MAX_TABS_PER_SESSION,
                });
            }
        }
        BridgeEvent::TitleChanged {
            tab_id, pane_id, ..
        }
        | BridgeEvent::Attention {
            tab_id, pane_id, ..
        } => {
            if existing.is_some_and(|s| {
                !s.tabs.contains_key(tab_id) && s.tabs.len() >= MAX_TABS_PER_SESSION
            }) {
                return Err(BridgeError::CapacityExceeded {
                    resource: "tabs",
                    max: MAX_TABS_PER_SESSION,
                });
            }
            if let Some(pid) = pane_id.as_deref()
                && existing.and_then(|s| s.tabs.get(tab_id)).is_some_and(|t| {
                    !t.panes.contains_key(pid) && t.panes.len() >= MAX_PANES_PER_TAB
                })
            {
                return Err(BridgeError::CapacityExceeded {
                    resource: "panes",
                    max: MAX_PANES_PER_TAB,
                });
            }
        }
        BridgeEvent::FocusChanged { .. } | BridgeEvent::SessionLifecycle { .. } => {}
    }
    Ok(())
}
