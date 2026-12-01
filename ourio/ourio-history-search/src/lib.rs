//! Per-tab, combined, and hierarchically scoped history search for Ourio (OUR-M3-4).
//!
//! This crate coordinates:
//! - **Hierarchical scoped search** (`All`, `Window`, `Workspace`, `ZellijSession`,
//!   `Tab`, `Pane`) resolving correlated `ATUIN_SESSION` UUIDs (including across
//!   Zellij pane/session resurrections) through [`ourio_session_map::SessionMapStore`].
//! - **Strict source separation** via [`HistorySource`] (`AtuinCommands`,
//!   `TerminalScrollback`, `HermesTranscripts`) — sources are never silently mixed.
//! - **Opt-in read-only Hermes transcripts** (`allow_hermes_transcripts = false`
//!   by default; fails closed with [`HistorySearchError::HermesTranscriptsDisabled`])
//!   with explicit pane/tab -> Hermes `session_id` correlation across resurrections
//!   and incognito exclusion.
//! - **Bounded per-pane scrollback** with ANSI/C1/Bidi/zero-width display
//!   sanitization and resurrection-aware scope/incognito matching.
//! - **Per-pane and per-tab incognito controls** ([`IncognitoRegistry`]) that
//!   suppress command/scrollback recording, latch active session IDs across
//!   toggles, and exclude incognito panes from combined and scoped search.
//!
//! # Privacy
//!
//! Command strings, scrollback contents, transcript text, search queries, and
//! local Hermes database paths are never emitted to `tracing` events or `Debug`
//! output.

mod atuin_cache;
pub mod error;
pub mod hermes;
pub mod incognito;
pub mod model;
pub mod sanitize;
pub mod scrollback;
pub mod ui_state;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::Mutex;

use ourio_atuin::ReadOnlyAtuinReader;
use ourio_session_map::SessionMapStore;

pub use error::HistorySearchError;
pub use hermes::HermesTranscriptReader;
pub use incognito::{IncognitoRegistry, PaneKey, TabKey};
pub use model::{
    DEFAULT_SEARCH_LIMIT, HistoryHit, HistoryScope, HistorySearchQuery, HistorySource,
    MultiSourceSearchQuery, MultiSourceSearchResponse, SourceSearchResult,
};
pub use sanitize::sanitize_display_snippet;
pub use scrollback::{
    DEFAULT_MAX_LINE_BYTES, DEFAULT_MAX_LINES_PER_PANE, DEFAULT_MAX_PANES,
    ScrollbackCoordinate, ScrollbackStore,
};
pub use ui_state::HistorySearchUiState;

use crate::atuin_cache::AtuinMemoryIndex;
use crate::model::effective_limit;
use crate::scrollback::{pane_session_set, resolve_scope_session_set};

/// Configuration for [`HistorySearchEngine`].
///
/// Hermes transcript search is disabled by default (`allow_hermes_transcripts = false`).
/// Its [`fmt::Debug`] implementation intentionally omits [`Self::hermes_db_path`].
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::HistorySearchConfig;
///
/// let cfg = HistorySearchConfig::default();
/// assert!(!cfg.allow_hermes_transcripts);
/// assert!(cfg.hermes_db_path.is_none());
/// ```
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HistorySearchConfig {
    /// Explicit opt-in flag allowing read-only queries against local Hermes
    /// transcripts. Defaults to `false`.
    pub allow_hermes_transcripts: bool,
    /// Optional absolute path to the local Hermes SQLite transcript database.
    pub hermes_db_path: Option<PathBuf>,
}

impl fmt::Debug for HistorySearchConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistorySearchConfig")
            .field("allow_hermes_transcripts", &self.allow_hermes_transcripts)
            .field("has_hermes_db_path", &self.hermes_db_path.is_some())
            .finish()
    }
}

/// Scoped, source-separated history search engine combining Atuin command
/// history, bounded terminal scrollback, optional read-only Hermes transcripts,
/// `SessionMapStore` correlation, and [`IncognitoRegistry`] controls.
pub struct HistorySearchEngine {
    atuin: ReadOnlyAtuinReader,
    atuin_cache: Mutex<Option<AtuinMemoryIndex>>,
    session_map: SessionMapStore,
    scrollback: ScrollbackStore,
    incognito: IncognitoRegistry,
    hermes_bindings: BTreeMap<String, Vec<ScrollbackCoordinate>>,
    config: HistorySearchConfig,
}

impl HistorySearchEngine {
    /// Construct a new [`HistorySearchEngine`] from a strictly read-only Atuin
    /// reader, a `SessionMapStore`, a bounded [`ScrollbackStore`], and
    /// [`HistorySearchConfig`].
    #[must_use]
    pub fn new(
        atuin: ReadOnlyAtuinReader,
        session_map: SessionMapStore,
        scrollback: ScrollbackStore,
        config: HistorySearchConfig,
    ) -> Self {
        Self {
            atuin,
            atuin_cache: Mutex::new(None),
            session_map,
            scrollback,
            incognito: IncognitoRegistry::default(),
            hermes_bindings: BTreeMap::new(),
            config,
        }
    }

    /// Refresh the read-only in-memory Atuin search index from `history.db`
    /// without mutating Atuin's database.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::Atuin`] if reading Atuin history fails.
    pub fn refresh(&self) -> Result<(), HistorySearchError> {
        let rebuilt = AtuinMemoryIndex::build(&self.atuin)?;
        let mut guard = match self.atuin_cache.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = Some(rebuilt);
        Ok(())
    }

    /// Return a shared reference to the engine's [`IncognitoRegistry`].
    #[must_use]
    pub fn incognito(&self) -> &IncognitoRegistry {
        &self.incognito
    }

    /// Return a mutable reference to the engine's [`IncognitoRegistry`].
    pub fn incognito_mut(&mut self) -> &mut IncognitoRegistry {
        &mut self.incognito
    }

    /// Toggle incognito mode for a pane while latching active `ATUIN_SESSION`
    /// UUIDs and correlated Hermes `session_id`s so toggling
    /// `true -> command -> false` never exposes commands or transcripts from
    /// the incognito window.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn set_pane_incognito(
        &mut self,
        session: impl Into<String>,
        tab_id: impl Into<String>,
        pane_id: impl Into<String>,
        enabled: bool,
    ) -> Result<(), HistorySearchError> {
        let session = session.into();
        let tab_id = tab_id.into();
        let pane_id = pane_id.into();
        let was_incognito = self.incognito.is_pane_incognito_with_session_map(
            &session,
            &tab_id,
            &pane_id,
            &self.session_map,
        )?;
        self.incognito.set_pane_incognito_with_session_map(
            session.clone(),
            tab_id.clone(),
            pane_id.clone(),
            enabled,
            &self.session_map,
        )?;
        if enabled || was_incognito {
            self.latch_hermes_sessions_for_scope(&HistoryScope::Pane {
                session,
                tab_id,
                pane_id,
            })?;
        }
        Ok(())
    }

    /// Toggle incognito mode for an entire tab while latching active
    /// `ATUIN_SESSION` UUIDs and correlated Hermes `session_id`s.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::SessionMap`] if querying `session_map` fails.
    pub fn set_tab_incognito(
        &mut self,
        session: impl Into<String>,
        tab_id: impl Into<String>,
        enabled: bool,
    ) -> Result<(), HistorySearchError> {
        let session = session.into();
        let tab_id = tab_id.into();
        let was_incognito = self.incognito.is_tab_incognito(&session, &tab_id);
        self.incognito.set_tab_incognito_with_session_map(
            session.clone(),
            tab_id.clone(),
            enabled,
            &self.session_map,
        )?;
        if enabled || was_incognito {
            self.latch_hermes_sessions_for_scope(&HistoryScope::Tab { session, tab_id })?;
        }
        Ok(())
    }

    /// Associate a Hermes transcript `session_id` with a terminal pane
    /// coordinate so scoped Hermes searches filter by pane/tab/workspace/window
    /// (including across resurrections) and incognito panes exclude their
    /// Hermes sessions.
    ///
    /// If the target pane (or a resurrection-linked pane) is currently
    /// incognito, the Hermes session is immediately latched as incognito.
    pub fn bind_hermes_session(
        &mut self,
        coordinate: ScrollbackCoordinate,
        hermes_session_id: impl Into<String>,
    ) {
        let session_id = hermes_session_id.into();
        let is_incog = self
            .incognito
            .is_pane_incognito_with_session_map(
                &coordinate.zellij_session,
                &coordinate.tab_id,
                &coordinate.pane_id,
                &self.session_map,
            )
            .unwrap_or(true);
        if is_incog {
            self.incognito
                .mark_hermes_session_incognito(session_id.clone());
        }
        let coords = self.hermes_bindings.entry(session_id).or_default();
        if !coords.contains(&coordinate) {
            coords.push(coordinate);
        }
    }

    /// Remove a previously registered Hermes `session_id` correlation.
    pub fn unbind_hermes_session(&mut self, hermes_session_id: &str) -> bool {
        self.hermes_bindings.remove(hermes_session_id).is_some()
    }

    /// Return a shared reference to the engine's [`ScrollbackStore`].
    #[must_use]
    pub fn scrollback(&self) -> &ScrollbackStore {
        &self.scrollback
    }

    /// Return a mutable reference to the engine's [`ScrollbackStore`].
    pub fn scrollback_mut(&mut self) -> &mut ScrollbackStore {
        &mut self.scrollback
    }

    /// Push a scrollback line respecting both direct and resurrection-linked
    /// incognito state via split field borrows (`&mut self.scrollback`,
    /// `&self.incognito`, `&self.session_map`).
    ///
    /// Returns `true` if the line was recorded, or `false` if suppressed.
    pub fn push_scrollback_line(
        &mut self,
        coordinate: &ScrollbackCoordinate,
        raw_line: &str,
        timestamp_nanos: i64,
    ) -> bool {
        let is_resurrected_incognito = self
            .incognito
            .is_pane_incognito_with_session_map(
                &coordinate.zellij_session,
                &coordinate.tab_id,
                &coordinate.pane_id,
                &self.session_map,
            )
            .unwrap_or(true);
        if is_resurrected_incognito {
            tracing::debug!("suppressed scrollback capture for incognito pane");
            return false;
        }
        self.scrollback.push_line_respecting_incognito(
            coordinate,
            raw_line,
            timestamp_nanos,
            &self.incognito,
        )
    }

    /// Return the active [`HistorySearchConfig`].
    #[must_use]
    pub fn config(&self) -> &HistorySearchConfig {
        &self.config
    }

    /// Execute a strictly single-source scoped history search.
    ///
    /// # Errors
    ///
    /// Returns [`HistorySearchError::HermesTranscriptsDisabled`] if
    /// [`HistorySource::HermesTranscripts`] is queried without opting in, or
    /// propagates underlying Atuin, SessionMap, path-guard, or SQLite errors.
    pub fn search(
        &self,
        query: &HistorySearchQuery,
    ) -> Result<SourceSearchResult, HistorySearchError> {
        let cap = effective_limit(query.limit);
        let hits = match query.source {
            HistorySource::AtuinCommands => {
                self.search_atuin(&query.scope, query.query.as_deref(), cap)?
            }
            HistorySource::TerminalScrollback => {
                self.scrollback.search_with_session_map(
                    &query.scope,
                    query.query.as_deref(),
                    cap,
                    &self.incognito,
                    &self.session_map,
                )?
            }
            HistorySource::HermesTranscripts => {
                self.search_hermes(&query.scope, query.query.as_deref(), cap)?
            }
        };

        tracing::debug!(
            source = ?query.source,
            result_count = hits.len(),
            "completed single-source history search"
        );

        Ok(SourceSearchResult {
            source: query.source,
            hits,
        })
    }

    /// Execute an explicit multi-source search returning strictly separated,
    /// source-tagged [`SourceSearchResult`] sections in caller order.
    ///
    /// Duplicate entries in `query.sources` are deduplicated while preserving
    /// first-seen order.
    ///
    /// # Errors
    ///
    /// Fails closed if any requested source fails (for example,
    /// [`HistorySearchError::HermesTranscriptsDisabled`]).
    pub fn search_multi(
        &self,
        query: &MultiSourceSearchQuery,
    ) -> Result<MultiSourceSearchResponse, HistorySearchError> {
        let mut seen = BTreeSet::new();
        let mut sections = Vec::with_capacity(query.sources.len());

        for &source in &query.sources {
            if !seen.insert(source) {
                continue;
            }
            let section = self.search(&HistorySearchQuery {
                scope: query.scope.clone(),
                source,
                query: query.query.clone(),
                limit: query.limit_per_source,
            })?;
            sections.push(section);
        }

        Ok(MultiSourceSearchResponse { sections })
    }

    fn search_atuin(
        &self,
        scope: &HistoryScope,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<HistoryHit>, HistorySearchError> {
        let excluded = if self.incognito.is_empty() {
            BTreeSet::new()
        } else {
            self.incognito.excluded_sessions(&self.session_map)?
        };

        let mut guard = match self.atuin_cache.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.is_none() {
            *guard = Some(AtuinMemoryIndex::build(&self.atuin)?);
        }
        let Some(ref index) = *guard else {
            return Ok(Vec::new());
        };

        match scope {
            HistoryScope::All => Ok(index.search_all(query, &excluded, limit)),
            _ => {
                let mut sessions = self.resolve_scope_sessions(scope)?;
                if !excluded.is_empty() {
                    sessions.retain(|s| !excluded.contains(&s.to_ascii_lowercase()));
                }
                if sessions.is_empty() {
                    return Ok(Vec::new());
                }
                Ok(index.search_sessions(&sessions, query, limit))
            }
        }
    }

    fn resolve_scope_sessions(
        &self,
        scope: &HistoryScope,
    ) -> Result<Vec<String>, HistorySearchError> {
        let sessions = match scope {
            HistoryScope::All => Vec::new(),
            HistoryScope::Window(id) => self.session_map.sessions_for_window(id)?,
            HistoryScope::Workspace(id) => self.session_map.sessions_for_workspace(id)?,
            HistoryScope::ZellijSession(name) => {
                self.session_map.sessions_for_zellij_session(name)?
            }
            HistoryScope::Tab { session, tab_id } => {
                self.session_map.sessions_for_tab(session, tab_id)?
            }
            HistoryScope::Pane {
                session,
                tab_id,
                pane_id,
            } => self
                .session_map
                .sessions_for_pane(session, tab_id, pane_id)?,
        };
        Ok(sessions)
    }

    fn search_hermes(
        &self,
        scope: &HistoryScope,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<HistoryHit>, HistorySearchError> {
        if !self.config.allow_hermes_transcripts {
            return Err(HistorySearchError::HermesTranscriptsDisabled);
        }
        let Some(ref path) = self.config.hermes_db_path else {
            return Err(HistorySearchError::MissingHermesDbPath);
        };
        let reader = HermesTranscriptReader::open(path)?;

        let excluded_hermes = self.resolve_excluded_hermes_sessions()?;
        let included_hermes = match scope {
            HistoryScope::All => None,
            _ => Some(self.resolve_scope_hermes_sessions(scope, &excluded_hermes)?),
        };

        reader.query(query, included_hermes.as_deref(), &excluded_hermes, limit)
    }

    fn resolve_excluded_hermes_sessions(
        &self,
    ) -> Result<BTreeSet<String>, HistorySearchError> {
        let mut excluded = self.incognito.explicit_hermes_sessions().clone();
        if self.hermes_bindings.is_empty() || self.incognito.is_empty() {
            return Ok(excluded);
        }
        let excluded_atuin =
            self.incognito.active_excluded_sessions(&self.session_map)?;
        for (hermes_id, coords) in &self.hermes_bindings {
            if excluded.contains(hermes_id) {
                continue;
            }
            for coord in coords {
                if self.incognito.is_pane_incognito(
                    &coord.zellij_session,
                    &coord.tab_id,
                    &coord.pane_id,
                ) {
                    excluded.insert(hermes_id.clone());
                    break;
                }
                if !excluded_atuin.is_empty() {
                    let pane_atuin = pane_session_set(&self.session_map, coord)?;
                    if pane_atuin.iter().any(|s| excluded_atuin.contains(s)) {
                        excluded.insert(hermes_id.clone());
                        break;
                    }
                }
            }
        }
        Ok(excluded)
    }

    fn resolve_scope_hermes_sessions(
        &self,
        scope: &HistoryScope,
        excluded_hermes: &BTreeSet<String>,
    ) -> Result<Vec<String>, HistorySearchError> {
        if self.hermes_bindings.is_empty() {
            return Ok(Vec::new());
        }
        let scope_atuin = resolve_scope_session_set(&self.session_map, scope)?;
        let mut included = Vec::new();
        for (hermes_id, coords) in &self.hermes_bindings {
            if excluded_hermes.contains(hermes_id) {
                continue;
            }
            let mut matched = false;
            for coord in coords {
                let direct_match = coord.matches_scope(scope);
                let resurrection_match = if !direct_match && !scope_atuin.is_empty() {
                    let pane_atuin = pane_session_set(&self.session_map, coord)?;
                    pane_atuin.iter().any(|s| scope_atuin.contains(s))
                } else {
                    false
                };
                if direct_match || resurrection_match {
                    matched = true;
                    break;
                }
            }
            if matched {
                included.push(hermes_id.clone());
            }
        }
        Ok(included)
    }

    fn latch_hermes_sessions_for_scope(
        &mut self,
        scope: &HistoryScope,
    ) -> Result<(), HistorySearchError> {
        let empty = BTreeSet::new();
        let matched = self.resolve_scope_hermes_sessions(scope, &empty)?;
        for hermes_id in matched {
            self.incognito.mark_hermes_session_incognito(hermes_id);
        }
        Ok(())
    }
}
