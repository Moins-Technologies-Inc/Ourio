//! Workspace switcher, fuzzy overview, scoped history search palette, and
//! Hermes resurrection controller composed for the Linux frontend host.

use ourio_hermes::{AltScreenTracker, SessionSerializationPolicy};
use ourio_history_search::{HistoryScope, HistorySearchUiState, HistorySource};
use ourio_switcher::{
    OverviewAction, OverviewItem, OverviewKey, SidebarEntry, SidebarMode, SidebarState,
    SwitcherSnapshot, WorkspaceOverview,
};
use ourio_workspace::WorkspaceRegistry;

/// Window edge the workspace sidebar is docked to (`ui.sidebar_position`).
///
/// # Examples
///
/// ```
/// use ourio_host::{SidebarDock, WorkspaceHostController};
///
/// assert_eq!(WorkspaceHostController::new().sidebar_dock(), SidebarDock::Left);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarDock {
    /// Docked to the left window edge.
    #[default]
    Left,
    /// Docked to the right window edge.
    Right,
}

/// Default expanded sidebar width in logical pixels (`ui.sidebar_width_px`).
const DEFAULT_SIDEBAR_WIDTH_PX: u16 = 240;

/// Unified controller for workspace sidebar/overview navigation, scoped
/// history search palette state, and Hermes resurrection hygiene policy.
///
/// # Examples
///
/// ```
/// use ourio_host::WorkspaceHostController;
/// use ourio_switcher::SidebarMode;
///
/// let mut ws = WorkspaceHostController::new();
/// assert_eq!(ws.sidebar_mode(), SidebarMode::Hidden);
/// assert_eq!(ws.toggle_sidebar(), SidebarMode::Expanded);
/// assert!(ws.toggle_history_palette());
/// ```
pub struct WorkspaceHostController {
    registry: WorkspaceRegistry,
    sidebar: SidebarState,
    sidebar_dock: SidebarDock,
    sidebar_enabled: bool,
    sidebar_width_px: u16,
    overview_enabled: bool,
    overview: WorkspaceOverview,
    overview_open: bool,
    history_ui: HistorySearchUiState,
    history_palette_open: bool,
    hermes_alt_screen: AltScreenTracker,
    hermes_policy: SessionSerializationPolicy,
}

impl Default for WorkspaceHostController {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceHostController {
    /// Construct a new [`WorkspaceHostController`] with hidden overlays and
    /// safe Hermes alt-screen serialization policy.
    #[must_use]
    pub fn new() -> Self {
        Self {
            registry: WorkspaceRegistry::new(),
            sidebar: SidebarState::new(SidebarMode::Hidden),
            sidebar_dock: SidebarDock::Left,
            sidebar_enabled: true,
            sidebar_width_px: DEFAULT_SIDEBAR_WIDTH_PX,
            overview_enabled: true,
            overview: WorkspaceOverview::from_snapshot(&SwitcherSnapshot::default()),
            overview_open: false,
            history_ui: HistorySearchUiState::new(
                HistoryScope::All,
                HistorySource::AtuinCommands,
            ),
            history_palette_open: false,
            hermes_alt_screen: AltScreenTracker::default(),
            hermes_policy: SessionSerializationPolicy::for_alt_screen_agents(),
        }
    }

    /// Return the underlying [`WorkspaceRegistry`].
    #[must_use]
    pub const fn registry(&self) -> &WorkspaceRegistry {
        &self.registry
    }

    /// Return a mutable reference to the underlying [`WorkspaceRegistry`].
    pub const fn registry_mut(&mut self) -> &mut WorkspaceRegistry {
        &mut self.registry
    }

    /// Apply the live UI settings (`ui.sidebar_position`, `ui.sidebar_width_px`,
    /// `ui.overview_grid`).
    ///
    /// `dock == None` is `sidebar_position = "hidden"`: the sidebar is closed
    /// and [`Self::toggle_sidebar`] becomes a no-op. `overview_enabled == false`
    /// closes an open overview and makes [`Self::toggle_overview`] a no-op.
    /// Enabling either again never opens it.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::{SidebarDock, SidebarMode, WorkspaceHostController};
    ///
    /// let mut ws = WorkspaceHostController::new();
    /// ws.apply_ui_settings(Some(SidebarDock::Right), 320, true);
    /// assert_eq!(ws.sidebar_dock(), SidebarDock::Right);
    /// assert_eq!(ws.sidebar_width_px(), 320);
    ///
    /// ws.apply_ui_settings(None, 320, true);
    /// assert_eq!(ws.toggle_sidebar(), SidebarMode::Hidden);
    /// ```
    pub fn apply_ui_settings(
        &mut self,
        dock: Option<SidebarDock>,
        sidebar_width_px: u16,
        overview_enabled: bool,
    ) {
        match dock {
            Some(dock) => {
                self.sidebar_dock = dock;
                self.sidebar_enabled = true;
            }
            None => {
                self.sidebar_enabled = false;
                self.sidebar.set_mode(SidebarMode::Hidden);
            }
        }
        self.sidebar_width_px = sidebar_width_px;
        self.overview_enabled = overview_enabled;
        if !overview_enabled {
            self.overview_open = false;
        }
    }

    /// Return the window edge the sidebar is docked to.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::{SidebarDock, WorkspaceHostController};
    ///
    /// let mut ws = WorkspaceHostController::new();
    /// assert_eq!(ws.sidebar_dock(), SidebarDock::Left);
    /// ws.apply_ui_settings(Some(SidebarDock::Right), 240, true);
    /// assert_eq!(ws.sidebar_dock(), SidebarDock::Right);
    /// ```
    #[must_use]
    pub const fn sidebar_dock(&self) -> SidebarDock {
        self.sidebar_dock
    }

    /// Return `false` when `ui.sidebar_position = "hidden"` disables the sidebar.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::{SidebarDock, WorkspaceHostController};
    ///
    /// let mut ws = WorkspaceHostController::new();
    /// assert!(ws.sidebar_enabled());
    /// ws.apply_ui_settings(None, 240, true);
    /// assert!(!ws.sidebar_enabled());
    /// ```
    #[must_use]
    pub const fn sidebar_enabled(&self) -> bool {
        self.sidebar_enabled
    }

    /// Return the expanded sidebar width in logical pixels.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::{SidebarDock, WorkspaceHostController};
    ///
    /// let mut ws = WorkspaceHostController::new();
    /// assert_eq!(ws.sidebar_width_px(), 240);
    /// ws.apply_ui_settings(Some(SidebarDock::Left), 320, true);
    /// assert_eq!(ws.sidebar_width_px(), 320);
    /// ```
    #[must_use]
    pub const fn sidebar_width_px(&self) -> u16 {
        self.sidebar_width_px
    }

    /// Return `false` when `ui.overview_grid = false` disables the overview.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::{SidebarDock, WorkspaceHostController};
    ///
    /// let mut ws = WorkspaceHostController::new();
    /// assert!(ws.overview_enabled());
    /// ws.apply_ui_settings(Some(SidebarDock::Left), 240, false);
    /// assert!(!ws.overview_enabled());
    /// assert!(!ws.toggle_overview());
    /// ```
    #[must_use]
    pub const fn overview_enabled(&self) -> bool {
        self.overview_enabled
    }

    /// Cycle the sidebar presentation mode (`Hidden -> Expanded -> Compact -> Hidden`).
    ///
    /// A no-op returning [`SidebarMode::Hidden`] while the sidebar is disabled.
    pub fn toggle_sidebar(&mut self) -> SidebarMode {
        if !self.sidebar_enabled {
            return SidebarMode::Hidden;
        }
        let next = match self.sidebar.mode() {
            SidebarMode::Hidden => SidebarMode::Expanded,
            SidebarMode::Expanded => SidebarMode::Compact,
            SidebarMode::Compact => SidebarMode::Hidden,
        };
        self.sidebar.set_mode(next);
        next
    }

    /// Return the current [`SidebarMode`].
    #[must_use]
    pub const fn sidebar_mode(&self) -> SidebarMode {
        self.sidebar.mode()
    }

    /// Return the current rendered sidebar entries.
    #[must_use]
    pub fn sidebar_entries(&self) -> Vec<SidebarEntry> {
        self.sidebar.entries()
    }

    /// Apply a fresh [`SwitcherSnapshot`] to both sidebar and fuzzy overview.
    pub fn apply_switcher_snapshot(&mut self, snapshot: SwitcherSnapshot) {
        self.overview = WorkspaceOverview::from_snapshot(&snapshot);
        self.sidebar.apply_snapshot(snapshot);
    }

    /// Toggle the workspace fuzzy overview overlay, returning the new open state.
    ///
    /// A no-op returning `false` while the overview is disabled.
    pub fn toggle_overview(&mut self) -> bool {
        if !self.overview_enabled {
            return false;
        }
        self.overview_open = !self.overview_open;
        if self.overview_open {
            self.history_palette_open = false;
        }
        self.overview_open
    }

    /// Return `true` when the workspace overview overlay is open.
    #[must_use]
    pub const fn is_overview_open(&self) -> bool {
        self.overview_open
    }

    /// Return the filtered overview items for overlay rendering.
    #[must_use]
    pub fn overview_items(&self) -> &[OverviewItem] {
        self.overview.filtered_items()
    }

    /// Return the zero-based selected index within [`Self::overview_items`], if any.
    #[must_use]
    pub const fn overview_selected_index(&self) -> Option<usize> {
        self.overview.selected_index()
    }

    /// Return the active fuzzy filter query in the workspace overview.
    #[must_use]
    pub fn overview_filter_query(&self) -> &str {
        self.overview.filter_query()
    }

    /// Update the fuzzy filter query in the workspace overview.
    pub fn set_overview_filter_query(&mut self, query: impl Into<String>) {
        self.overview.set_filter_query(query);
    }

    /// Handle a keyboard navigation command while the overview is open.
    pub fn handle_overview_key(&mut self, key: OverviewKey) -> OverviewAction {
        let action = self.overview.handle_key(key);
        if matches!(
            action,
            OverviewAction::Dismissed
                | OverviewAction::SwitchWorkspace(_)
                | OverviewAction::AttachSession(_)
                | OverviewAction::ResurrectSession(_)
        ) {
            self.overview_open = false;
        }
        action
    }

    /// Toggle the scoped history search palette, returning the new open state.
    pub fn toggle_history_palette(&mut self) -> bool {
        self.history_palette_open = !self.history_palette_open;
        if self.history_palette_open {
            self.overview_open = false;
        }
        self.history_palette_open
    }

    /// Return `true` when the history search palette overlay is open.
    #[must_use]
    pub const fn is_history_palette_open(&self) -> bool {
        self.history_palette_open
    }

    /// Update the active history search palette query.
    pub fn set_history_query(&mut self, query: impl Into<String>) {
        self.history_ui.set_query(query);
    }

    /// Return a shared reference to the scoped history search UI state.
    #[must_use]
    pub const fn history_ui(&self) -> &HistorySearchUiState {
        &self.history_ui
    }

    /// Return a mutable reference to the scoped history search UI state.
    pub const fn history_ui_mut(&mut self) -> &mut HistorySearchUiState {
        &mut self.history_ui
    }

    /// Return the Hermes alt-screen tracker.
    #[must_use]
    pub const fn hermes_alt_screen(&self) -> &AltScreenTracker {
        &self.hermes_alt_screen
    }

    /// Return the Hermes session serialization policy (`serialize_pane_viewport false`).
    #[must_use]
    pub const fn hermes_policy(&self) -> &SessionSerializationPolicy {
        &self.hermes_policy
    }
}
