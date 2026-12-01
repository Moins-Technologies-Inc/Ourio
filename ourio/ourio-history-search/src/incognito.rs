//! Per-pane and per-tab private/incognito controls that suppress command and
//! scrollback recording and exclude incognito panes from combined search.

use std::collections::BTreeSet;

use ourio_session_map::SessionMapStore;

use crate::error::HistorySearchError;

/// Logical key identifying a single Zellij pane.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneKey {
    /// Logical Zellij session name.
    pub session: String,
    /// Logical Zellij tab identifier.
    pub tab_id: String,
    /// Logical Zellij pane identifier.
    pub pane_id: String,
}

/// Logical key identifying a single Zellij tab.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TabKey {
    /// Logical Zellij session name.
    pub session: String,
    /// Logical Zellij tab identifier.
    pub tab_id: String,
}

/// Tracks private/incognito state per pane and per tab.
///
/// When a pane or its enclosing tab is incognito:
/// - [`Self::should_record_command`] returns `false` so new commands are not
///   recorded.
/// - Scrollback capture is suppressed.
/// - All `ATUIN_SESSION` UUIDs and Hermes `session_id`s correlated with that
///   pane or tab (including across resurrections) are excluded from combined
///   and scoped history search.
/// - Enabling incognito via [`Self::set_pane_incognito_with_session_map`] or
///   [`Self::set_tab_incognito_with_session_map`] latches active `ATUIN_SESSION`
///   UUIDs into `explicit_sessions` so toggling `true -> command -> false` never
///   exposes commands recorded during the incognito window.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::IncognitoRegistry;
///
/// let mut reg = IncognitoRegistry::default();
/// assert!(reg.should_record_command("zj-1", "tab-1", "pane-1"));
/// reg.set_pane_incognito("zj-1", "tab-1", "pane-1", true);
/// assert!(reg.is_pane_incognito("zj-1", "tab-1", "pane-1"));
/// assert!(!reg.should_record_command("zj-1", "tab-1", "pane-1"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncognitoRegistry {
    incognito_panes: BTreeSet<PaneKey>,
    incognito_tabs: BTreeSet<TabKey>,
    explicit_sessions: BTreeSet<String>,
    explicit_hermes_sessions: BTreeSet<String>,
}

impl IncognitoRegistry {
    /// Toggle incognito mode for a specific pane `(session, tab_id, pane_id)`.
    pub fn set_pane_incognito(
        &mut self,
        session: impl Into<String>,
        tab_id: impl Into<String>,
        pane_id: impl Into<String>,
        enabled: bool,
    ) {
        let key = PaneKey {
            session: session.into(),
            tab_id: tab_id.into(),
            pane_id: pane_id.into(),
        };
        if enabled {
            self.incognito_panes.insert(key);
        } else {
            self.incognito_panes.remove(&key);
        }
        tracing::debug!(
            enabled,
            incognito_pane_count = self.incognito_panes.len(),
            "updated pane incognito toggle"
        );
    }

    /// Toggle incognito mode for a specific pane while latching all active
    /// `ATUIN_SESSION` UUIDs (including resurrection-linked ancestors) into
    /// `explicit_sessions` so toggling `true -> command -> false` never exposes
    /// commands from the incognito window.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn set_pane_incognito_with_session_map(
        &mut self,
        session: impl Into<String>,
        tab_id: impl Into<String>,
        pane_id: impl Into<String>,
        enabled: bool,
        session_map: &SessionMapStore,
    ) -> Result<(), HistorySearchError> {
        let key = PaneKey {
            session: session.into(),
            tab_id: tab_id.into(),
            pane_id: pane_id.into(),
        };
        if enabled {
            let sessions =
                session_map.sessions_for_pane(&key.session, &key.tab_id, &key.pane_id)?;
            for s in sessions {
                self.explicit_sessions.insert(s.to_ascii_lowercase());
            }
            self.incognito_panes.insert(key);
        } else {
            let was_incognito = self.is_pane_incognito_with_session_map(
                &key.session,
                &key.tab_id,
                &key.pane_id,
                session_map,
            )?;
            let target_sessions: BTreeSet<String> = if was_incognito {
                session_map
                    .sessions_for_pane(&key.session, &key.tab_id, &key.pane_id)?
                    .into_iter()
                    .map(|s| s.to_ascii_lowercase())
                    .collect()
            } else {
                BTreeSet::new()
            };
            self.incognito_panes.remove(&key);
            if was_incognito {
                // Latch any sessions bound while the pane (or its resurrection
                // lineage) was incognito, and clear any overlapping lineage
                // pane keys so toggling off exits active incognito cleanly.
                for s in &target_sessions {
                    self.explicit_sessions.insert(s.clone());
                }
                if !target_sessions.is_empty() {
                    let mut lineage_keys_to_remove = Vec::new();
                    for existing in &self.incognito_panes {
                        let existing_sessions = session_map.sessions_for_pane(
                            &existing.session,
                            &existing.tab_id,
                            &existing.pane_id,
                        )?;
                        if existing_sessions
                            .iter()
                            .any(|s| target_sessions.contains(&s.to_ascii_lowercase()))
                        {
                            for s in existing_sessions {
                                self.explicit_sessions.insert(s.to_ascii_lowercase());
                            }
                            lineage_keys_to_remove.push(existing.clone());
                        }
                    }
                    for lineage_key in lineage_keys_to_remove {
                        self.incognito_panes.remove(&lineage_key);
                    }
                }
            }
        }
        tracing::debug!(
            enabled,
            incognito_pane_count = self.incognito_panes.len(),
            latched_session_count = self.explicit_sessions.len(),
            "updated pane incognito toggle with session latching"
        );
        Ok(())
    }

    /// Toggle incognito mode for an entire tab `(session, tab_id)`.
    pub fn set_tab_incognito(
        &mut self,
        session: impl Into<String>,
        tab_id: impl Into<String>,
        enabled: bool,
    ) {
        let key = TabKey {
            session: session.into(),
            tab_id: tab_id.into(),
        };
        if enabled {
            self.incognito_tabs.insert(key);
        } else {
            self.incognito_tabs.remove(&key);
        }
        tracing::debug!(
            enabled,
            incognito_tab_count = self.incognito_tabs.len(),
            "updated tab incognito toggle"
        );
    }

    /// Toggle incognito mode for an entire tab while latching all active
    /// `ATUIN_SESSION` UUIDs (including resurrection-linked ancestors) into
    /// `explicit_sessions` so toggling `true -> command -> false` never exposes
    /// commands from the incognito window.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn set_tab_incognito_with_session_map(
        &mut self,
        session: impl Into<String>,
        tab_id: impl Into<String>,
        enabled: bool,
        session_map: &SessionMapStore,
    ) -> Result<(), HistorySearchError> {
        let key = TabKey {
            session: session.into(),
            tab_id: tab_id.into(),
        };
        if enabled {
            let sessions = session_map.sessions_for_tab(&key.session, &key.tab_id)?;
            for s in sessions {
                self.explicit_sessions.insert(s.to_ascii_lowercase());
            }
            self.incognito_tabs.insert(key);
        } else if self.incognito_tabs.remove(&key) {
            let sessions = session_map.sessions_for_tab(&key.session, &key.tab_id)?;
            for s in sessions {
                self.explicit_sessions.insert(s.to_ascii_lowercase());
            }
        }
        tracing::debug!(
            enabled,
            incognito_tab_count = self.incognito_tabs.len(),
            latched_session_count = self.explicit_sessions.len(),
            "updated tab incognito toggle with session latching"
        );
        Ok(())
    }

    /// Explicitly mark an `ATUIN_SESSION` UUID as incognito (useful before a
    /// pane binding is flushed to `SessionMapStore`).
    pub fn mark_session_incognito(&mut self, atuin_session_id: impl Into<String>) {
        self.explicit_sessions
            .insert(atuin_session_id.into().to_ascii_lowercase());
    }

    /// Explicitly mark a Hermes transcript `session_id` as incognito so it is
    /// excluded from both combined (`All`) and scoped Hermes transcript searches.
    pub fn mark_hermes_session_incognito(
        &mut self,
        hermes_session_id: impl Into<String>,
    ) {
        self.explicit_hermes_sessions
            .insert(hermes_session_id.into());
    }

    /// Return `true` if `hermes_session_id` is explicitly marked incognito.
    #[must_use]
    pub fn is_hermes_session_incognito(&self, hermes_session_id: &str) -> bool {
        self.explicit_hermes_sessions.contains(hermes_session_id)
    }

    /// Return the set of explicitly marked incognito Hermes `session_id`s.
    #[must_use]
    pub fn explicit_hermes_sessions(&self) -> &BTreeSet<String> {
        &self.explicit_hermes_sessions
    }

    /// Return `true` if the tab `(session, tab_id)` is marked incognito.
    #[must_use]
    pub fn is_tab_incognito(&self, session: &str, tab_id: &str) -> bool {
        self.incognito_tabs
            .iter()
            .any(|tab| tab.session == session && tab.tab_id == tab_id)
    }

    /// Return `true` if the pane `(session, tab_id, pane_id)` or its parent tab
    /// is marked incognito.
    #[must_use]
    pub fn is_pane_incognito(&self, session: &str, tab_id: &str, pane_id: &str) -> bool {
        if self.is_tab_incognito(session, tab_id) {
            return true;
        }
        self.incognito_panes.iter().any(|pane| {
            pane.session == session && pane.tab_id == tab_id && pane.pane_id == pane_id
        })
    }

    /// Return `true` if `(session, tab_id, pane_id)` is incognito either directly
    /// or via resurrection-linked `ATUIN_SESSION` overlap in `session_map`.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn is_pane_incognito_with_session_map(
        &self,
        session: &str,
        tab_id: &str,
        pane_id: &str,
        session_map: &SessionMapStore,
    ) -> Result<bool, HistorySearchError> {
        if self.is_pane_incognito(session, tab_id, pane_id) {
            return Ok(true);
        }
        if self.incognito_panes.is_empty() && self.incognito_tabs.is_empty() {
            return Ok(false);
        }
        let excluded = self.active_excluded_sessions(session_map)?;
        if excluded.is_empty() {
            return Ok(false);
        }
        let pane_sessions = match session_map.sessions_for_pane(session, tab_id, pane_id)
        {
            Ok(s) => s,
            Err(ourio_session_map::SessionMapError::InvalidIdentifier { .. }) => {
                Vec::new()
            }
            Err(err) => return Err(HistorySearchError::SessionMap(err)),
        };
        Ok(pane_sessions
            .iter()
            .any(|s| excluded.contains(&s.to_ascii_lowercase())))
    }

    /// Return `true` when shell commands in `(session, tab_id, pane_id)` may be
    /// recorded, or `false` when incognito mode suppresses recording.
    #[must_use]
    pub fn should_record_command(
        &self,
        session: &str,
        tab_id: &str,
        pane_id: &str,
    ) -> bool {
        !self.is_pane_incognito(session, tab_id, pane_id)
    }

    /// Return `true` if no panes, tabs, Atuin sessions, or Hermes sessions are
    /// currently marked incognito.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.incognito_panes.is_empty()
            && self.incognito_tabs.is_empty()
            && self.explicit_sessions.is_empty()
            && self.explicit_hermes_sessions.is_empty()
    }

    /// Resolve `ATUIN_SESSION` UUIDs associated ONLY with currently active
    /// incognito panes and tabs via `session_map` (excluding historically
    /// latched `explicit_sessions`).
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn active_excluded_sessions(
        &self,
        session_map: &SessionMapStore,
    ) -> Result<BTreeSet<String>, HistorySearchError> {
        let mut excluded = BTreeSet::new();
        if self.incognito_panes.is_empty() && self.incognito_tabs.is_empty() {
            return Ok(excluded);
        }

        for pane in &self.incognito_panes {
            let sessions = session_map.sessions_for_pane(
                &pane.session,
                &pane.tab_id,
                &pane.pane_id,
            )?;
            for s in sessions {
                excluded.insert(s.to_ascii_lowercase());
            }
        }

        for tab in &self.incognito_tabs {
            let sessions = session_map.sessions_for_tab(&tab.session, &tab.tab_id)?;
            for s in sessions {
                excluded.insert(s.to_ascii_lowercase());
            }
        }

        Ok(excluded)
    }

    /// Resolve all `ATUIN_SESSION` UUIDs associated with currently active
    /// incognito panes and tabs via `session_map`, unioned with any explicitly
    /// marked or historically latched sessions.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn excluded_sessions(
        &self,
        session_map: &SessionMapStore,
    ) -> Result<BTreeSet<String>, HistorySearchError> {
        let mut excluded = self.active_excluded_sessions(session_map)?;
        excluded.extend(self.explicit_sessions.iter().cloned());
        Ok(excluded)
    }
}
