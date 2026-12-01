//! Linux OuroSearch runner provider with deterministic fuzzy/prefix ranking,
//! Atuin/incognito privacy filtering, sanitized display text, and JSON IPC envelopes.

mod ranking;
pub mod types;

use std::fmt;

use tracing::debug;

use crate::error::RunnerError;
use crate::privacy::RunnerPrivacyConfig;
use crate::sanitize::{sanitize_command_payload, sanitize_subtitle, sanitize_title};
use crate::search::ranking::{compare_results, score_candidate};

pub use crate::search::types::{
    RecentCommandRecord, RunnerActivation, RunnerIndexSnapshot, RunnerQueryRequest,
    RunnerQueryResponse, RunnerResult, RunnerResultKind, TabRecord, WorkspaceRecord,
    ZellijSessionRecord,
};

/// Maximum permitted byte length of an incoming JSON IPC request (`16 KiB`).
pub const MAX_IPC_REQUEST_BYTES: usize = 16 * 1024;

/// Upper bound on results returned by a single runner query.
pub const MAX_RUNNER_RESULTS: usize = 200;

/// Linux OuroSearch runner provider indexing Ourio workspaces, Zellij sessions,
/// tabs, and opt-in recent commands with strict privacy enforcement.
///
/// Implements a redacted [`fmt::Debug`] so sensitive history or filter contents are never logged.
///
/// # Examples
///
/// ```
/// use ourio_runner::{OuroSearchProvider, RunnerIndexSnapshot, RunnerPrivacyConfig};
///
/// let provider = OuroSearchProvider::with_snapshot(
///     RunnerPrivacyConfig::default(),
///     RunnerIndexSnapshot::default(),
/// );
/// assert!(provider.search("core", 10).is_empty());
/// ```
#[derive(Clone)]
pub struct OuroSearchProvider {
    privacy: RunnerPrivacyConfig,
    snapshot: RunnerIndexSnapshot,
}

impl fmt::Debug for OuroSearchProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OuroSearchProvider")
            .field(
                "include_recent_commands",
                &self.privacy.include_recent_commands,
            )
            .field(
                "redact_secret_commands",
                &self.privacy.redact_secret_commands,
            )
            .field(
                "excluded_workspaces_len",
                &self.privacy.excluded_workspaces.len(),
            )
            .field("incognito_panes_len", &self.privacy.incognito_panes.len())
            .field(
                "command_filter_patterns_len",
                &self.privacy.command_filter_patterns.len(),
            )
            .field("snapshot", &self.snapshot)
            .finish()
    }
}

impl OuroSearchProvider {
    /// Creates an empty provider with the given privacy policy.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{OuroSearchProvider, RunnerPrivacyConfig};
    ///
    /// let provider = OuroSearchProvider::new(RunnerPrivacyConfig::default());
    /// assert!(!provider.privacy().include_recent_commands);
    /// ```
    #[must_use]
    pub fn new(privacy: RunnerPrivacyConfig) -> Self {
        Self {
            privacy,
            snapshot: RunnerIndexSnapshot::default(),
        }
    }

    /// Creates a provider pre-populated with an initial [`RunnerIndexSnapshot`].
    #[must_use]
    pub const fn with_snapshot(
        privacy: RunnerPrivacyConfig,
        snapshot: RunnerIndexSnapshot,
    ) -> Self {
        Self { privacy, snapshot }
    }

    /// Replaces the indexed snapshot.
    pub fn update_snapshot(&mut self, snapshot: RunnerIndexSnapshot) {
        self.snapshot = snapshot;
    }

    /// Returns the active privacy configuration.
    #[must_use]
    pub const fn privacy(&self) -> &RunnerPrivacyConfig {
        &self.privacy
    }

    /// Replaces the active privacy configuration.
    pub fn update_privacy(&mut self, privacy: RunnerPrivacyConfig) {
        self.privacy = privacy;
    }

    /// Executes a deterministic fuzzy/prefix search over the current snapshot,
    /// returning at most `max_results.min(MAX_RUNNER_RESULTS)` sanitized, privacy-filtered items.
    ///
    /// Returns an empty list if `query` contains non-whitespace characters that sanitize
    /// completely to empty (for example pure ANSI/zero-width control sequences).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{
    ///     OuroSearchProvider, RunnerIndexSnapshot, RunnerPrivacyConfig, WorkspaceRecord,
    /// };
    ///
    /// let mut snap = RunnerIndexSnapshot::default();
    /// snap.workspaces.push(WorkspaceRecord {
    ///     id: "ws-1".to_owned(),
    ///     title: "Backend".to_owned(),
    ///     subtitle: None,
    ///     cwd_label: None,
    ///     active: true,
    ///     tab_count: 1,
    /// });
    /// let provider = OuroSearchProvider::with_snapshot(RunnerPrivacyConfig::default(), snap);
    /// assert_eq!(provider.search("back", 5).len(), 1);
    /// ```
    #[must_use]
    pub fn search(&self, query: &str, max_results: usize) -> Vec<RunnerResult> {
        let effective_max = max_results.min(MAX_RUNNER_RESULTS);
        if effective_max == 0 {
            return Vec::new();
        }

        let sanitized_query = sanitize_title(query);
        if !query.trim().is_empty() && sanitized_query.is_empty() {
            return Vec::new();
        }

        let normalized_query = sanitized_query.to_lowercase();
        let mut results = Vec::new();

        self.collect_workspaces(&normalized_query, &mut results);
        self.collect_zellij_sessions(&normalized_query, &mut results);
        self.collect_tabs(&normalized_query, &mut results);
        self.collect_recent_commands(&normalized_query, &mut results);

        results.sort_by(compare_results);
        results.truncate(effective_max);

        debug!(
            query_len = normalized_query.len(),
            result_count = results.len(),
            include_recent_commands = self.privacy.include_recent_commands,
            "ourosearch runner query completed"
        );

        results
    }

    /// Handles a serialized JSON [`RunnerQueryRequest`] and returns a serialized
    /// JSON [`RunnerQueryResponse`].
    ///
    /// # Errors
    ///
    /// Returns [`RunnerError::RequestTooLarge`] if `request_json` exceeds
    /// [`MAX_IPC_REQUEST_BYTES`], or [`RunnerError::InvalidJson`] (classified without
    /// echoing raw input) if deserialization or serialization fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::{OuroSearchProvider, RunnerPrivacyConfig};
    ///
    /// let provider = OuroSearchProvider::new(RunnerPrivacyConfig::default());
    /// let out = provider.handle_json_request(r#"{"query":"test","max_results":5}"#).unwrap();
    /// assert!(out.contains("\"results\":[]"));
    /// ```
    pub fn handle_json_request(&self, request_json: &str) -> Result<String, RunnerError> {
        if request_json.len() > MAX_IPC_REQUEST_BYTES {
            return Err(RunnerError::RequestTooLarge {
                bytes: request_json.len(),
                max_bytes: MAX_IPC_REQUEST_BYTES,
            });
        }

        let request: RunnerQueryRequest =
            serde_json::from_str(request_json).map_err(|err| RunnerError::from_json_error(&err))?;

        let sanitized_query = sanitize_title(&request.query);
        let results = if !request.query.trim().is_empty() && sanitized_query.is_empty() {
            Vec::new()
        } else {
            self.search(&sanitized_query, request.max_results)
        };
        let response = RunnerQueryResponse {
            query: sanitized_query,
            results,
        };

        serde_json::to_string(&response).map_err(|err| RunnerError::from_json_error(&err))
    }

    fn collect_workspaces(&self, query: &str, out: &mut Vec<RunnerResult>) {
        for ws in &self.snapshot.workspaces {
            if self.privacy.is_workspace_excluded(&ws.id) {
                continue;
            }
            let title = sanitize_title(&ws.title);
            let subtitle_raw = match (&ws.subtitle, &ws.cwd_label) {
                (Some(sub), Some(cwd)) => {
                    format!("{sub} · {cwd} · {} tabs", ws.tab_count)
                }
                (Some(sub), None) => format!("{sub} · {} tabs", ws.tab_count),
                (None, Some(cwd)) => format!("{cwd} · {} tabs", ws.tab_count),
                (None, None) => format!("Workspace · {} tabs", ws.tab_count),
            };
            let subtitle = sanitize_subtitle(&subtitle_raw);

            if let Some(base_score) = score_candidate(query, &title, &subtitle) {
                let active_boost = if ws.active { 15 } else { 0 };
                out.push(RunnerResult {
                    id: format!("workspace:{}", ws.id),
                    kind: RunnerResultKind::Workspace,
                    title,
                    subtitle,
                    score: base_score
                        .saturating_add(RunnerResultKind::Workspace.kind_score_boost())
                        .saturating_add(active_boost),
                    activation: RunnerActivation::FocusWorkspace {
                        workspace_id: ws.id.clone(),
                    },
                });
            }
        }
    }

    fn collect_zellij_sessions(&self, query: &str, out: &mut Vec<RunnerResult>) {
        for session in &self.snapshot.zellij_sessions {
            if let Some(ws_id) = session.workspace_id.as_deref()
                && self.privacy.is_workspace_excluded(ws_id)
            {
                continue;
            }
            let title = sanitize_title(&session.name);
            let state_label = if session.exited {
                "exited"
            } else if session.attached {
                "attached"
            } else {
                "detached"
            };
            let subtitle = sanitize_subtitle(&format!(
                "Zellij session ({state_label}, {} panes)",
                session.pane_count
            ));

            if let Some(base_score) = score_candidate(query, &title, &subtitle) {
                let attached_boost = if session.attached { 12 } else { 0 };
                out.push(RunnerResult {
                    id: format!("zellij:{}", session.name),
                    kind: RunnerResultKind::ZellijSession,
                    title,
                    subtitle,
                    score: base_score
                        .saturating_add(RunnerResultKind::ZellijSession.kind_score_boost())
                        .saturating_add(attached_boost),
                    activation: RunnerActivation::AttachZellijSession {
                        session_name: session.name.clone(),
                    },
                });
            }
        }
    }

    fn collect_tabs(&self, query: &str, out: &mut Vec<RunnerResult>) {
        for tab in &self.snapshot.tabs {
            if self.privacy.is_workspace_excluded(&tab.workspace_id) {
                continue;
            }
            if let Some(pane_id) = tab.pane_id.as_deref()
                && self.privacy.is_pane_incognito(pane_id)
            {
                continue;
            }
            let title = sanitize_title(&tab.title);
            let subtitle = sanitize_subtitle(&format!("Tab in {}", tab.workspace_id));

            if let Some(base_score) = score_candidate(query, &title, &subtitle) {
                let active_boost = if tab.active { 8 } else { 0 };
                out.push(RunnerResult {
                    id: format!("tab:{}:{}", tab.workspace_id, tab.id),
                    kind: RunnerResultKind::Tab,
                    title,
                    subtitle,
                    score: base_score
                        .saturating_add(RunnerResultKind::Tab.kind_score_boost())
                        .saturating_add(active_boost),
                    activation: RunnerActivation::FocusTab {
                        workspace_id: tab.workspace_id.clone(),
                        tab_id: tab.id.clone(),
                    },
                });
            }
        }
    }

    fn collect_recent_commands(&self, query: &str, out: &mut Vec<RunnerResult>) {
        if !self.privacy.include_recent_commands {
            return;
        }

        for cmd in &self.snapshot.recent_commands {
            if !self.privacy.is_command_permitted(
                &cmd.command,
                cmd.workspace_id.as_deref(),
                cmd.pane_id.as_deref(),
                cmd.incognito,
            ) {
                continue;
            }

            let Some(command_payload) = sanitize_command_payload(&cmd.command) else {
                continue;
            };

            if !self.privacy.is_command_permitted(
                &command_payload,
                cmd.workspace_id.as_deref(),
                cmd.pane_id.as_deref(),
                cmd.incognito,
            ) {
                continue;
            }

            let title = sanitize_title(&command_payload);
            if title.is_empty() {
                continue;
            }
            let subtitle = match cmd.exit_code {
                Some(code) => sanitize_subtitle(&format!("Recent command · exit {code}")),
                None => sanitize_subtitle("Recent command"),
            };

            if let Some(base_score) = score_candidate(query, &title, &subtitle) {
                out.push(RunnerResult {
                    id: format!("command:{}", cmd.id),
                    kind: RunnerResultKind::RecentCommand,
                    title,
                    subtitle,
                    score: base_score
                        .saturating_add(RunnerResultKind::RecentCommand.kind_score_boost()),
                    activation: RunnerActivation::InsertCommand {
                        command: command_payload,
                        workspace_id: cmd.workspace_id.clone(),
                    },
                });
            }
        }
    }
}
