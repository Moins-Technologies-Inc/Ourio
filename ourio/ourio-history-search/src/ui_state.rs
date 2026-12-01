//! Pure UI state controller for per-tab, combined, and scoped history search
//! with explicit source tabs and selection navigation.

use std::fmt;

use crate::HistorySearchEngine;
use crate::error::HistorySearchError;
use crate::model::{
    DEFAULT_SEARCH_LIMIT, HistoryScope, HistorySearchQuery, HistorySource,
    MultiSourceSearchQuery, MultiSourceSearchResponse, SourceSearchResult,
};

/// Synchronous UI state/view-model driving per-tab, combined, and scoped
/// history search controls without coupling to a specific GUI toolkit.
///
/// Its [`fmt::Debug`] implementation intentionally redacts the active query text.
///
/// # Examples
///
/// ```rust
/// use ourio_history_search::{HistoryScope, HistorySearchUiState, HistorySource};
///
/// let mut ui = HistorySearchUiState::new(HistoryScope::All, HistorySource::AtuinCommands);
/// ui.set_query("cargo test");
/// assert_eq!(ui.scope(), &HistoryScope::All);
/// assert_eq!(ui.source(), HistorySource::AtuinCommands);
/// assert!(!format!("{ui:?}").contains("cargo test"));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct HistorySearchUiState {
    scope: HistoryScope,
    source: HistorySource,
    query: String,
    limit: usize,
    selected_index: Option<usize>,
    last_hit_count: usize,
}

impl fmt::Debug for HistorySearchUiState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistorySearchUiState")
            .field("scope", &self.scope)
            .field("source", &self.source)
            .field("has_query", &!self.query.is_empty())
            .field("limit", &self.limit)
            .field("selected_index", &self.selected_index)
            .field("last_hit_count", &self.last_hit_count)
            .finish()
    }
}

impl HistorySearchUiState {
    /// Initialize UI search state with an explicit starting scope and source.
    #[must_use]
    pub fn new(scope: HistoryScope, source: HistorySource) -> Self {
        Self {
            scope,
            source,
            query: String::new(),
            limit: DEFAULT_SEARCH_LIMIT,
            selected_index: None,
            last_hit_count: 0,
        }
    }

    /// Return the currently selected [`HistoryScope`].
    #[must_use]
    pub fn scope(&self) -> &HistoryScope {
        &self.scope
    }

    /// Change the active [`HistoryScope`] and reset selection and hit count.
    pub fn set_scope(&mut self, scope: HistoryScope) {
        self.scope = scope;
        self.selected_index = None;
        self.last_hit_count = 0;
    }

    /// Return the currently selected [`HistorySource`].
    #[must_use]
    pub fn source(&self) -> HistorySource {
        self.source
    }

    /// Switch the active [`HistorySource`] tab and reset selection and hit count.
    pub fn set_source(&mut self, source: HistorySource) {
        self.source = source;
        self.selected_index = None;
        self.last_hit_count = 0;
    }

    /// Return the current search query text.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Update the search query text and reset selection and hit count.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.selected_index = None;
        self.last_hit_count = 0;
    }

    /// Return the maximum result limit per source.
    #[must_use]
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Set the maximum result limit per source and reset selection and hit count.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
        self.selected_index = None;
        self.last_hit_count = 0;
    }

    /// Return the currently highlighted result index, if any.
    #[must_use]
    pub fn selected_index(&self) -> Option<usize> {
        self.selected_index
    }

    /// Move selection to the next hit (clamped to the last hit).
    pub fn select_next(&mut self) {
        if self.last_hit_count == 0 {
            self.selected_index = None;
            return;
        }
        let max_idx = self.last_hit_count.saturating_sub(1);
        self.selected_index = Some(match self.selected_index {
            Some(idx) => idx.saturating_add(1).min(max_idx),
            None => 0,
        });
    }

    /// Move selection to the previous hit (clamped to `0`).
    pub fn select_previous(&mut self) {
        if self.last_hit_count == 0 {
            self.selected_index = None;
            return;
        }
        self.selected_index = Some(match self.selected_index {
            Some(idx) => idx.saturating_sub(1),
            None => 0,
        });
    }

    /// Execute the active single-source query against `engine` and update the
    /// selection cursor.
    ///
    /// Resets `last_hit_count` and `selected_index` before querying so a failed
    /// search never leaves stale navigable selection state behind.
    ///
    /// # Errors
    ///
    /// Propagates any [`HistorySearchError`] returned by `engine.search`.
    pub fn execute(
        &mut self,
        engine: &HistorySearchEngine,
    ) -> Result<SourceSearchResult, HistorySearchError> {
        self.last_hit_count = 0;
        self.selected_index = None;
        let query_opt = if self.query.is_empty() {
            None
        } else {
            Some(self.query.clone())
        };
        let result = engine.search(&HistorySearchQuery {
            scope: self.scope.clone(),
            source: self.source,
            query: query_opt,
            limit: self.limit,
        })?;
        self.last_hit_count = result.hits.len();
        self.selected_index = if result.hits.is_empty() {
            None
        } else {
            Some(0)
        };
        Ok(result)
    }

    /// Execute an explicit multi-source query against `engine`, keeping every
    /// source in its own separate section.
    ///
    /// # Errors
    ///
    /// Propagates any [`HistorySearchError`] returned by `engine.search_multi`.
    pub fn execute_multi(
        &self,
        engine: &HistorySearchEngine,
        sources: Vec<HistorySource>,
    ) -> Result<MultiSourceSearchResponse, HistorySearchError> {
        let query_opt = if self.query.is_empty() {
            None
        } else {
            Some(self.query.clone())
        };
        engine.search_multi(&MultiSourceSearchQuery {
            scope: self.scope.clone(),
            sources,
            query: query_opt,
            limit_per_source: self.limit,
        })
    }
}
