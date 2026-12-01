//! Public query, scope, source, and redacted result types for
//! `ourio-history-search`.

use std::fmt;

/// Default maximum number of hits returned per source when a query sets
/// `limit == 0`.
pub const DEFAULT_SEARCH_LIMIT: usize = 200;

/// Hierarchical scope controlling which Ourio windows, workspaces, Zellij
/// sessions, tabs, or panes are searched.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::HistoryScope;
///
/// let tab = HistoryScope::Tab {
///     session: "zj-main".to_owned(),
///     tab_id: "tab-1".to_owned(),
/// };
/// assert_ne!(tab, HistoryScope::All);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HistoryScope {
    /// Combined search across all non-incognito sessions.
    All,
    /// Restrict to sessions correlated with a specific Ourio window ID.
    Window(String),
    /// Restrict to sessions correlated with a specific Ourio workspace ID.
    Workspace(String),
    /// Restrict to sessions correlated with a specific Zellij session name
    /// (including resurrected predecessor sessions).
    ZellijSession(String),
    /// Restrict to sessions correlated with a specific Zellij tab
    /// (including resurrected predecessor panes).
    Tab {
        /// Logical Zellij session name.
        session: String,
        /// Logical Zellij tab identifier.
        tab_id: String,
    },
    /// Restrict to sessions correlated with a specific Zellij pane
    /// (including resurrected predecessor panes).
    Pane {
        /// Logical Zellij session name.
        session: String,
        /// Logical Zellij tab identifier.
        tab_id: String,
        /// Logical Zellij pane identifier.
        pane_id: String,
    },
}

/// Explicit history data source.
///
/// Sources are never silently merged; every query explicitly names one source
/// (or an ordered list of sources returned in separate source-tagged sections).
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::HistorySource;
///
/// assert_ne!(HistorySource::AtuinCommands, HistorySource::TerminalScrollback);
/// assert_ne!(HistorySource::AtuinCommands, HistorySource::HermesTranscripts);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HistorySource {
    /// Shell commands read strictly read-only from Atuin's `history.db`.
    AtuinCommands,
    /// Bounded in-memory terminal scrollback captured per pane/tab.
    TerminalScrollback,
    /// Local Hermes agent transcripts (strictly opt-in, read-only SQLite).
    HermesTranscripts,
}

/// Single-source scoped history search query.
///
/// Its [`fmt::Debug`] implementation intentionally redacts [`Self::query`] so
/// user search terms never leak into logs.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::{HistoryScope, HistorySearchQuery, HistorySource};
///
/// let q = HistorySearchQuery {
///     scope: HistoryScope::All,
///     source: HistorySource::AtuinCommands,
///     query: Some("cargo test".to_owned()),
///     limit: 200,
/// };
/// assert!(!format!("{q:?}").contains("cargo test"));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct HistorySearchQuery {
    /// Hierarchical scope to search.
    pub scope: HistoryScope,
    /// Explicit single source to query.
    pub source: HistorySource,
    /// Optional case-insensitive ASCII substring query.
    pub query: Option<String>,
    /// Maximum hits to return (`0` defaults to [`DEFAULT_SEARCH_LIMIT`]).
    pub limit: usize,
}

impl fmt::Debug for HistorySearchQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistorySearchQuery")
            .field("scope", &self.scope)
            .field("source", &self.source)
            .field("has_query", &self.query.is_some())
            .field("limit", &self.limit)
            .finish()
    }
}

/// Multi-source scoped history search query returning strictly separated,
/// source-tagged sections.
///
/// Its [`fmt::Debug`] implementation intentionally redacts [`Self::query`].
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::{HistoryScope, HistorySource, MultiSourceSearchQuery};
///
/// let q = MultiSourceSearchQuery {
///     scope: HistoryScope::All,
///     sources: vec![HistorySource::AtuinCommands, HistorySource::TerminalScrollback],
///     query: Some("needle".to_owned()),
///     limit_per_source: 100,
/// };
/// assert!(!format!("{q:?}").contains("needle"));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct MultiSourceSearchQuery {
    /// Hierarchical scope to search.
    pub scope: HistoryScope,
    /// Explicit ordered list of sources to query (never silently mixed).
    pub sources: Vec<HistorySource>,
    /// Optional case-insensitive ASCII substring query.
    pub query: Option<String>,
    /// Maximum hits to return per source (`0` defaults to [`DEFAULT_SEARCH_LIMIT`]).
    pub limit_per_source: usize,
}

impl fmt::Debug for MultiSourceSearchQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MultiSourceSearchQuery")
            .field("scope", &self.scope)
            .field("sources", &self.sources)
            .field("has_query", &self.query.is_some())
            .field("limit_per_source", &self.limit_per_source)
            .finish()
    }
}

/// A single source-tagged history hit returned by a search query.
///
/// Its [`fmt::Debug`] implementation intentionally redacts [`Self::display_snippet`]
/// so commands, scrollback lines, and transcripts cannot leak into logs.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::{HistoryHit, HistorySource};
///
/// let hit = HistoryHit {
///     id: "row-1".to_owned(),
///     source: HistorySource::AtuinCommands,
///     timestamp_nanos: 1_700_000_000_000_000_000,
///     display_snippet: "secret-command".to_owned(),
///     cwd: Some("/tmp".to_owned()),
///     session_id: Some("sess-1".to_owned()),
///     exit_code: Some(0),
///     role: None,
/// };
/// assert!(!format!("{hit:?}").contains("secret-command"));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryHit {
    /// Stable record identifier within its source.
    pub id: String,
    /// Explicit source this hit originated from.
    pub source: HistorySource,
    /// Event timestamp in nanoseconds since the Unix epoch.
    pub timestamp_nanos: i64,
    /// Sanitized single-line display snippet (ANSI/C1/Bidi stripped).
    pub display_snippet: String,
    /// Optional working directory (populated for [`HistorySource::AtuinCommands`]).
    pub cwd: Option<String>,
    /// Optional session identifier (`ATUIN_SESSION` or Hermes `session_id`).
    pub session_id: Option<String>,
    /// Optional exit status code (populated for [`HistorySource::AtuinCommands`]).
    pub exit_code: Option<i64>,
    /// Optional transcript role (populated for [`HistorySource::HermesTranscripts`]).
    pub role: Option<String>,
}

impl fmt::Debug for HistoryHit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryHit")
            .field("id", &self.id)
            .field("source", &self.source)
            .field("timestamp_nanos", &self.timestamp_nanos)
            .field("display_snippet", &"<redacted>")
            .field("has_cwd", &self.cwd.is_some())
            .field("session_id", &self.session_id)
            .field("exit_code", &self.exit_code)
            .field("role", &self.role)
            .finish()
    }
}

/// Results for a single [`HistorySource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSearchResult {
    /// The explicit source queried.
    pub source: HistorySource,
    /// Sanitized, source-tagged hits ordered newest-first.
    pub hits: Vec<HistoryHit>,
}

/// Results for a multi-source query, preserving strict source separation in
/// distinct [`SourceSearchResult`] sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiSourceSearchResponse {
    /// Strictly separated per-source result sections in requested order.
    pub sections: Vec<SourceSearchResult>,
}

/// Resolve an effective non-zero limit from a caller-supplied value.
#[must_use]
pub(crate) fn effective_limit(limit: usize) -> usize {
    if limit == 0 {
        DEFAULT_SEARCH_LIMIT
    } else {
        limit
    }
}
