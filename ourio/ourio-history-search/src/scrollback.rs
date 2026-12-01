//! Bounded per-pane in-memory terminal scrollback ring-buffer with incognito
//! suppression, resurrection-aware scope matching, and ANSI/C1/Bidi display
//! sanitization.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use ourio_session_map::{SessionMapError, SessionMapStore};

use crate::error::HistorySearchError;
use crate::incognito::{IncognitoRegistry, PaneKey};
use crate::model::{HistoryHit, HistoryScope, HistorySource, effective_limit};
use crate::sanitize::sanitize_and_truncate;

/// Default maximum lines retained per pane in [`ScrollbackStore`].
pub const DEFAULT_MAX_LINES_PER_PANE: usize = 2_000;

/// Default maximum UTF-8 byte length retained per scrollback line.
pub const DEFAULT_MAX_LINE_BYTES: usize = 4_096;

/// Default maximum distinct panes retained in [`ScrollbackStore`].
pub const DEFAULT_MAX_PANES: usize = 512;

/// Logical coordinate identifying the pane that produced a scrollback line.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::ScrollbackCoordinate;
///
/// let coord = ScrollbackCoordinate {
///     window_id: "win-1".to_owned(),
///     workspace_id: "ws-1".to_owned(),
///     zellij_session: "zj-1".to_owned(),
///     tab_id: "tab-1".to_owned(),
///     pane_id: "pane-1".to_owned(),
/// };
/// assert_eq!(coord.pane_id, "pane-1");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollbackCoordinate {
    /// Ourio window identifier.
    pub window_id: String,
    /// Ourio workspace identifier.
    pub workspace_id: String,
    /// Logical Zellij session name.
    pub zellij_session: String,
    /// Logical Zellij tab identifier.
    pub tab_id: String,
    /// Logical Zellij pane identifier.
    pub pane_id: String,
}

impl ScrollbackCoordinate {
    pub(crate) fn pane_key(&self) -> PaneKey {
        PaneKey {
            session: self.zellij_session.clone(),
            tab_id: self.tab_id.clone(),
            pane_id: self.pane_id.clone(),
        }
    }

    pub(crate) fn matches_scope(&self, scope: &HistoryScope) -> bool {
        match scope {
            HistoryScope::All => true,
            HistoryScope::Window(id) => self.window_id == *id,
            HistoryScope::Workspace(id) => self.workspace_id == *id,
            HistoryScope::ZellijSession(name) => self.zellij_session == *name,
            HistoryScope::Tab { session, tab_id } => {
                self.zellij_session == *session && self.tab_id == *tab_id
            }
            HistoryScope::Pane {
                session,
                tab_id,
                pane_id,
            } => {
                self.zellij_session == *session
                    && self.tab_id == *tab_id
                    && self.pane_id == *pane_id
            }
        }
    }
}

#[derive(Clone)]
struct ScrollbackLine {
    seq: u64,
    timestamp_nanos: i64,
    sanitized_text: String,
    lowercase_text: String,
}

impl fmt::Debug for ScrollbackLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScrollbackLine")
            .field("seq", &self.seq)
            .field("timestamp_nanos", &self.timestamp_nanos)
            .field("text", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone)]
struct PaneBuffer {
    coordinate: ScrollbackCoordinate,
    last_seq: u64,
    lines: VecDeque<ScrollbackLine>,
}

/// Bounded in-memory ring-buffer of terminal scrollback lines keyed by pane.
///
/// Display snippets are capped at 64 KiB raw input, sanitized immediately on
/// ingestion (stripping ANSI CSI/OSC/DCS/ESC, C0/C1 controls, Unicode Bidi
/// overrides/isolates, and zero-width/tag characters), and then truncated to
/// `max_line_bytes` valid UTF-8 bytes.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::{
///     HistoryScope, IncognitoRegistry, ScrollbackCoordinate, ScrollbackStore,
/// };
///
/// let mut store = ScrollbackStore::new(2, 256);
/// let coord = ScrollbackCoordinate {
///     window_id: "win-1".to_owned(),
///     workspace_id: "ws-1".to_owned(),
///     zellij_session: "zj-1".to_owned(),
///     tab_id: "tab-1".to_owned(),
///     pane_id: "pane-1".to_owned(),
/// };
/// store.push_line(&coord, "first", 1);
/// store.push_line(&coord, "second", 2);
/// store.push_line(&coord, "third", 3);
/// let hits = store.search(&HistoryScope::All, None, 10, &IncognitoRegistry::default());
/// assert_eq!(hits.len(), 2);
/// assert_eq!(hits.first().map(|h| h.display_snippet.as_str()), Some("third"));
/// ```
#[derive(Debug, Clone)]
pub struct ScrollbackStore {
    max_lines_per_pane: usize,
    max_line_bytes: usize,
    max_panes: usize,
    next_seq: u64,
    panes: BTreeMap<PaneKey, PaneBuffer>,
}

impl Default for ScrollbackStore {
    fn default() -> Self {
        Self::with_max_panes(
            DEFAULT_MAX_LINES_PER_PANE,
            DEFAULT_MAX_LINE_BYTES,
            DEFAULT_MAX_PANES,
        )
    }
}

impl ScrollbackStore {
    /// Create a new bounded scrollback store with [`DEFAULT_MAX_PANES`].
    ///
    /// Both `max_lines_per_pane` and `max_line_bytes` are clamped to at least `1`.
    #[must_use]
    pub fn new(max_lines_per_pane: usize, max_line_bytes: usize) -> Self {
        Self::with_max_panes(max_lines_per_pane, max_line_bytes, DEFAULT_MAX_PANES)
    }

    /// Create a new bounded scrollback store with an explicit `max_panes` cap.
    ///
    /// All limits are clamped to at least `1`.
    #[must_use]
    pub fn with_max_panes(
        max_lines_per_pane: usize,
        max_line_bytes: usize,
        max_panes: usize,
    ) -> Self {
        Self {
            max_lines_per_pane: max_lines_per_pane.max(1),
            max_line_bytes: max_line_bytes.max(1),
            max_panes: max_panes.max(1),
            next_seq: 1,
            panes: BTreeMap::new(),
        }
    }

    /// Return the number of panes currently tracked in this store.
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// Remove all retained scrollback lines for `(session, tab_id, pane_id)`.
    ///
    /// Returns `true` if a pane buffer was removed, or `false` if not present.
    pub fn remove_pane(&mut self, session: &str, tab_id: &str, pane_id: &str) -> bool {
        let key = PaneKey {
            session: session.to_owned(),
            tab_id: tab_id.to_owned(),
            pane_id: pane_id.to_owned(),
        };
        self.panes.remove(&key).is_some()
    }

    /// Append a line to the ring-buffer for `coordinate`, applying the 64 KiB
    /// raw DoS cap, stripping ANSI/C1/Bidi/zero-width controls, and truncating
    /// visible UTF-8 output to `max_line_bytes`.
    pub fn push_line(
        &mut self,
        coordinate: &ScrollbackCoordinate,
        raw_line: &str,
        timestamp_nanos: i64,
    ) {
        let sanitized_text = sanitize_and_truncate(raw_line, self.max_line_bytes);
        let lowercase_text = sanitized_text.to_ascii_lowercase();

        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);

        let key = coordinate.pane_key();
        if !self.panes.contains_key(&key) && self.panes.len() >= self.max_panes {
            self.evict_lru_pane();
        }

        let entry = self.panes.entry(key).or_insert_with(|| PaneBuffer {
            coordinate: coordinate.clone(),
            last_seq: seq,
            lines: VecDeque::with_capacity(self.max_lines_per_pane.min(64)),
        });
        entry.coordinate = coordinate.clone();
        entry.last_seq = seq;
        if entry.lines.len() >= self.max_lines_per_pane {
            let _ = entry.lines.pop_front();
        }
        entry.lines.push_back(ScrollbackLine {
            seq,
            timestamp_nanos,
            sanitized_text,
            lowercase_text,
        });
    }

    /// Append a line only if the target pane/tab is NOT incognito in `incognito`.
    ///
    /// Returns `true` if the line was recorded, or `false` if suppressed.
    pub fn push_line_respecting_incognito(
        &mut self,
        coordinate: &ScrollbackCoordinate,
        raw_line: &str,
        timestamp_nanos: i64,
        incognito: &IncognitoRegistry,
    ) -> bool {
        if !incognito.should_record_command(
            &coordinate.zellij_session,
            &coordinate.tab_id,
            &coordinate.pane_id,
        ) {
            tracing::debug!("suppressed scrollback capture for incognito pane");
            return false;
        }
        self.push_line(coordinate, raw_line, timestamp_nanos);
        true
    }

    /// Search retained scrollback lines matching `scope` and optional substring
    /// `query`, excluding any pane or tab marked incognito in `incognito`.
    #[must_use]
    pub fn search(
        &self,
        scope: &HistoryScope,
        query: Option<&str>,
        limit: usize,
        incognito: &IncognitoRegistry,
    ) -> Vec<HistoryHit> {
        let cap = effective_limit(limit);
        let needle = query.filter(|q| !q.is_empty()).map(str::to_ascii_lowercase);

        let mut matches: Vec<(i64, u64, HistoryHit)> = Vec::new();
        for buf in self.panes.values() {
            if !buf.coordinate.matches_scope(scope) {
                continue;
            }
            if incognito.is_pane_incognito(
                &buf.coordinate.zellij_session,
                &buf.coordinate.tab_id,
                &buf.coordinate.pane_id,
            ) {
                continue;
            }
            collect_matching_lines(buf, needle.as_deref(), &mut matches);
        }

        finalize_hits(matches, cap)
    }

    /// Search retained scrollback lines resolving resurrection-linked pane and
    /// session coordinates via `session_map` both when matching `scope` and
    /// when expanding [`IncognitoRegistry`] exclusions.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn search_with_session_map(
        &self,
        scope: &HistoryScope,
        query: Option<&str>,
        limit: usize,
        incognito: &IncognitoRegistry,
        session_map: &SessionMapStore,
    ) -> Result<Vec<HistoryHit>, HistorySearchError> {
        let cap = effective_limit(limit);
        let needle = query.filter(|q| !q.is_empty()).map(str::to_ascii_lowercase);

        let excluded_sessions = incognito.active_excluded_sessions(session_map)?;
        let scope_sessions = resolve_scope_session_set(session_map, scope)?;

        let mut matches: Vec<(i64, u64, HistoryHit)> = Vec::new();
        for buf in self.panes.values() {
            if incognito.is_pane_incognito(
                &buf.coordinate.zellij_session,
                &buf.coordinate.tab_id,
                &buf.coordinate.pane_id,
            ) {
                continue;
            }

            let pane_sessions = if !excluded_sessions.is_empty()
                || (!matches!(scope, HistoryScope::All) && !scope_sessions.is_empty())
            {
                pane_session_set(session_map, &buf.coordinate)?
            } else {
                BTreeSet::new()
            };

            if !excluded_sessions.is_empty()
                && pane_sessions.iter().any(|s| excluded_sessions.contains(s))
            {
                continue;
            }

            let scope_match = buf.coordinate.matches_scope(scope)
                || (!scope_sessions.is_empty()
                    && pane_sessions.iter().any(|s| scope_sessions.contains(s)));
            if !scope_match {
                continue;
            }

            collect_matching_lines(buf, needle.as_deref(), &mut matches);
        }

        Ok(finalize_hits(matches, cap))
    }

    fn evict_lru_pane(&mut self) {
        let oldest_key = self
            .panes
            .iter()
            .min_by_key(|(_, buf)| buf.last_seq)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest_key {
            let _ = self.panes.remove(&key);
        }
    }
}

fn collect_matching_lines(
    buf: &PaneBuffer,
    needle: Option<&str>,
    matches: &mut Vec<(i64, u64, HistoryHit)>,
) {
    for line in &buf.lines {
        if let Some(q) = needle
            && !line.lowercase_text.contains(q)
        {
            continue;
        }
        matches.push((
            line.timestamp_nanos,
            line.seq,
            HistoryHit {
                id: format!("scrollback-{}", line.seq),
                source: HistorySource::TerminalScrollback,
                timestamp_nanos: line.timestamp_nanos,
                display_snippet: line.sanitized_text.clone(),
                cwd: None,
                session_id: Some(buf.coordinate.zellij_session.clone()),
                exit_code: None,
                role: None,
            },
        ));
    }
}

fn finalize_hits(
    mut matches: Vec<(i64, u64, HistoryHit)>,
    cap: usize,
) -> Vec<HistoryHit> {
    matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    matches.truncate(cap);
    let hits: Vec<HistoryHit> = matches.into_iter().map(|(_, _, h)| h).collect();
    tracing::debug!(
        result_count = hits.len(),
        "completed terminal scrollback history search"
    );
    hits
}

pub(crate) fn resolve_scope_session_set(
    session_map: &SessionMapStore,
    scope: &HistoryScope,
) -> Result<BTreeSet<String>, HistorySearchError> {
    let sessions = match scope {
        HistoryScope::All => Vec::new(),
        HistoryScope::Window(id) => session_map.sessions_for_window(id)?,
        HistoryScope::Workspace(id) => session_map.sessions_for_workspace(id)?,
        HistoryScope::ZellijSession(name) => {
            session_map.sessions_for_zellij_session(name)?
        }
        HistoryScope::Tab { session, tab_id } => {
            session_map.sessions_for_tab(session, tab_id)?
        }
        HistoryScope::Pane {
            session,
            tab_id,
            pane_id,
        } => session_map.sessions_for_pane(session, tab_id, pane_id)?,
    };
    Ok(sessions
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect())
}

pub(crate) fn pane_session_set(
    session_map: &SessionMapStore,
    coord: &ScrollbackCoordinate,
) -> Result<BTreeSet<String>, HistorySearchError> {
    match session_map.sessions_for_pane(
        &coord.zellij_session,
        &coord.tab_id,
        &coord.pane_id,
    ) {
        Ok(sessions) => Ok(sessions
            .into_iter()
            .map(|s| s.to_ascii_lowercase())
            .collect()),
        Err(SessionMapError::InvalidIdentifier { .. }) => Ok(BTreeSet::new()),
        Err(err) => Err(HistorySearchError::SessionMap(err)),
    }
}
