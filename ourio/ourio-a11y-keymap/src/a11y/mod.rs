//! Linux AccessKit accessibility tree snapshot and incremental diff builder.

mod actions;
mod sanitize;
mod settings;
mod validate;

pub use actions::{A11yActionEvent, A11yActionSink, A11yStateProvider, AtSpiAdapter};
pub use sanitize::{
    MAX_LABEL_CHARS, MAX_PANE_TEXT_CHARS, sanitize_label, sanitize_pane_text,
};
pub use settings::{
    SettingsDialogNode, SettingsItemNode, SettingsSectionTabNode, redacted_item_value,
};
pub use validate::{TreeValidationError, validate_full_tree_update};

use accesskit::{
    Action, ActionRequest, Node, NodeId, Role, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use actions::{NodeTarget, translate_action_request};
use std::collections::{BTreeMap, BTreeSet};

const TAG_SHIFT: u32 = 59;
const LOCAL_ID_MASK: u64 = (1_u64 << TAG_SHIFT) - 1;
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Interactive control role for sidebar buttons and toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlRole {
    /// Standard push button.
    Button,
    /// Toggleable button with pressed state.
    ToggleButton,
}

/// Interactive sidebar or toolbar control node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlNode {
    /// Stable application-assigned control identifier.
    pub id: u64,
    /// Human-readable control label.
    pub label: String,
    /// Semantic role for the control.
    pub role: ControlRole,
    /// Whether a toggle control is currently pressed.
    pub is_pressed: bool,
    /// Whether the control is currently disabled.
    pub is_disabled: bool,
}

/// Terminal pane state exposed to assistive technology.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneNode {
    /// Stable application-assigned pane identifier (may repeat across tabs/workspaces).
    pub id: u64,
    /// Pane title (for example shell or running command).
    pub title: String,
    /// Bounded visible terminal text snapshot.
    pub visible_text: String,
}

/// Terminal tab state containing one or more panes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabNode {
    /// Stable application-assigned tab identifier (may repeat across workspaces).
    pub id: u64,
    /// Tab title.
    pub title: String,
    /// Whether this tab is selected in its workspace.
    pub is_selected: bool,
    /// Panes belonging to this tab.
    pub panes: Vec<PaneNode>,
}

/// Workspace state containing tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceNode {
    /// Stable application-assigned workspace identifier.
    pub id: u64,
    /// Workspace display name.
    pub name: String,
    /// Whether this workspace is currently active/selected.
    pub is_selected: bool,
    /// Tabs belonging to this workspace.
    pub tabs: Vec<TabNode>,
}

/// Single entry in the command history palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntryNode {
    /// Stable entry identifier.
    pub id: u64,
    /// Entry label or summary.
    pub label: String,
    /// Command preview text.
    pub command_preview: String,
}

/// Modal command history search palette overlay state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPaletteNode {
    /// Whether the palette dialog is currently open.
    pub is_open: bool,
    /// Current search query text.
    pub query: String,
    /// Matching history entries.
    pub items: Vec<HistoryEntryNode>,
    /// Currently selected item ID, if any.
    pub selected_id: Option<u64>,
}

/// Logical keyboard focus target within an Ourio window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusTarget {
    /// Focus is on the root window itself.
    Window,
    /// Focus is on a workspace item by ID.
    Workspace(u64),
    /// Focus is on a tab by ID.
    Tab(u64),
    /// Focus is on a terminal pane by ID.
    Pane(u64),
    /// Focus is on a sidebar control by ID.
    Control(u64),
    /// Focus is on the history palette search input.
    HistorySearch,
    /// Focus is on a specific history palette entry by ID.
    HistoryItem(u64),
    /// Focus is on a settings panel section tab by index.
    SettingsSectionTab(usize),
    /// Focus is on the settings panel filter input.
    SettingsFilterInput,
    /// Focus is on a specific settings panel item by ID.
    SettingsItem(u64),
    /// Focus is on the elevated-change confirmation modal inside the settings panel.
    SettingsConfirmDialog,
}

/// Complete accessibility snapshot input for one Ourio window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowState {
    /// Stable window identifier.
    pub id: u64,
    /// Window title.
    pub title: String,
    /// Workspaces in display order.
    pub workspaces: Vec<WorkspaceNode>,
    /// Interactive sidebar controls in display order.
    pub controls: Vec<ControlNode>,
    /// Optional command history palette overlay.
    pub history_palette: Option<HistoryPaletteNode>,
    /// Optional in-terminal live settings panel overlay.
    pub settings_panel: Option<SettingsDialogNode>,
    /// Current keyboard focus target.
    pub focus: FocusTarget,
}

/// Deterministic node kinds used for tagged non-zero `NodeId` allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKind {
    /// Root window node.
    Window,
    /// Workspace navigation container.
    WorkspaceNav,
    /// Individual workspace node.
    Workspace,
    /// Tab list container for a workspace.
    TabList,
    /// Individual tab node.
    Tab,
    /// Individual terminal pane node.
    Pane,
    /// Sidebar controls container.
    ControlsRegion,
    /// Individual interactive control.
    Control,
    /// History palette dialog container.
    HistoryDialog,
    /// History palette search input.
    HistorySearchInput,
    /// History palette results list.
    HistoryList,
    /// Individual history palette result item.
    HistoryItem,
    /// In-terminal live settings dialog container.
    SettingsDialog,
    /// Settings panel section tab.
    SettingsSectionTab,
    /// Settings panel filter input.
    SettingsFilterInput,
    /// Individual setting row in the settings panel.
    SettingsItem,
}

impl NodeKind {
    const fn tag(self) -> u64 {
        match self {
            Self::Window => 1,
            Self::WorkspaceNav => 2,
            Self::Workspace => 3,
            Self::TabList => 4,
            Self::Tab => 5,
            Self::Pane => 6,
            Self::ControlsRegion => 7,
            Self::Control => 8,
            Self::HistoryDialog => 9,
            Self::HistorySearchInput => 10,
            Self::HistoryList => 11,
            Self::HistoryItem => 12,
            Self::SettingsDialog => 13,
            Self::SettingsSectionTab => 14,
            Self::SettingsFilterInput => 15,
            Self::SettingsItem => 16,
        }
    }
}

/// Allocate a deterministic, non-zero `NodeId` for a `(NodeKind, local_id)` pair.
///
/// The top 5 bits carry a non-zero `NodeKind` namespace tag (`1..=16`), ensuring the
/// returned `NodeId` is never `0` and never collides across different node kinds.
///
/// # Example
///
/// ```
/// use accesskit::NodeId;
/// use ourio_a11y_keymap::a11y::{NodeKind, node_id_for};
///
/// let id = node_id_for(NodeKind::Window, 1);
/// assert_ne!(id, NodeId(0));
/// ```
#[must_use]
pub fn node_id_for(kind: NodeKind, local_id: u64) -> NodeId {
    NodeId((kind.tag() << TAG_SHIFT) | (local_id & LOCAL_ID_MASK))
}

/// Allocate a deterministic, non-zero `NodeId` scoped by a hierarchical path.
///
/// Uses 64-bit FNV-1a over `path` combined with the 5-bit `NodeKind` namespace tag so
/// identical local IDs in different workspaces, tabs, or positions map to distinct `NodeId`s.
///
/// # Example
///
/// ```
/// use ourio_a11y_keymap::a11y::{NodeKind, node_id_for_path};
///
/// let a = node_id_for_path(NodeKind::Tab, &[1, 0, 10, 0, 1]);
/// let b = node_id_for_path(NodeKind::Tab, &[1, 1, 11, 0, 1]);
/// assert_ne!(a, b);
/// ```
#[must_use]
pub fn node_id_for_path(kind: NodeKind, path: &[u64]) -> NodeId {
    let mut hash = FNV_OFFSET_BASIS;
    for &segment in path {
        for byte in segment.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    NodeId((kind.tag() << TAG_SHIFT) | (hash & LOCAL_ID_MASK))
}

struct NodeIdAllocator {
    used: BTreeSet<NodeId>,
}

impl NodeIdAllocator {
    fn new() -> Self {
        Self {
            used: BTreeSet::new(),
        }
    }

    fn alloc_local(&mut self, kind: NodeKind, local_id: u64) -> NodeId {
        self.insert_unique(kind, local_id & LOCAL_ID_MASK)
    }

    fn alloc_path(&mut self, kind: NodeKind, path: &[u64]) -> NodeId {
        let initial = node_id_for_path(kind, path).0 & LOCAL_ID_MASK;
        self.insert_unique(kind, initial)
    }

    fn insert_unique(&mut self, kind: NodeKind, mut payload: u64) -> NodeId {
        loop {
            let candidate = NodeId((kind.tag() << TAG_SHIFT) | (payload & LOCAL_ID_MASK));
            if self.used.insert(candidate) {
                return candidate;
            }
            payload = payload.wrapping_add(1) & LOCAL_ID_MASK;
        }
    }
}

/// Synchronous AccessKit tree snapshot and incremental diff builder.
#[derive(Debug, Default)]
pub struct A11yTreeBuilder {
    previous_nodes: BTreeMap<NodeId, Node>,
    previous_root: Option<NodeId>,
    node_targets: BTreeMap<NodeId, NodeTarget>,
}

impl A11yTreeBuilder {
    /// Create a fresh builder with no prior snapshot state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a complete `TreeUpdate` for `state` without mutating incremental state.
    #[must_use]
    pub fn build_full_update(&self, state: &WindowState) -> TreeUpdate {
        let snapshot = build_snapshot(state);
        tracing::debug!(
            window_id = state.id,
            node_count = snapshot.nodes.len(),
            focus_id = snapshot.focus.0,
            "built full accessibility tree update"
        );
        let mut info = TreeInfo::new(snapshot.root_id);
        info.toolkit_name = Some("Ourio".into());
        TreeUpdate {
            nodes: snapshot.nodes.into_iter().collect(),
            tree: Some(info),
            tree_id: TreeId::ROOT,
            focus: snapshot.focus,
        }
    }

    /// Build an incremental `TreeUpdate` containing only added or modified nodes since the last call.
    ///
    /// The first call (or any call where the root `NodeId` changes) emits a full snapshot with
    /// `tree: Some(TreeInfo)`. Also refreshes the internal action-target lookup table.
    #[must_use]
    pub fn build_incremental_update(&mut self, state: &WindowState) -> TreeUpdate {
        let snapshot = build_snapshot(state);
        self.node_targets = snapshot.targets;

        if self.previous_root != Some(snapshot.root_id) {
            self.previous_root = Some(snapshot.root_id);
            self.previous_nodes = snapshot.nodes.clone();
            let mut info = TreeInfo::new(snapshot.root_id);
            info.toolkit_name = Some("Ourio".into());
            tracing::debug!(
                window_id = state.id,
                node_count = snapshot.nodes.len(),
                focus_id = snapshot.focus.0,
                "emitted initial incremental accessibility snapshot"
            );
            return TreeUpdate {
                nodes: snapshot.nodes.into_iter().collect(),
                tree: Some(info),
                tree_id: TreeId::ROOT,
                focus: snapshot.focus,
            };
        }

        let mut changed = Vec::new();
        for (id, node) in &snapshot.nodes {
            if self.previous_nodes.get(id) != Some(node) {
                changed.push((*id, node.clone()));
            }
        }
        self.previous_nodes = snapshot.nodes;

        tracing::debug!(
            window_id = state.id,
            changed_nodes = changed.len(),
            focus_id = snapshot.focus.0,
            "emitted incremental accessibility diff"
        );

        TreeUpdate {
            nodes: changed,
            tree: None,
            tree_id: TreeId::ROOT,
            focus: snapshot.focus,
        }
    }

    /// Translate an incoming `accesskit::ActionRequest` against the latest incremental snapshot.
    #[must_use]
    pub fn translate_action(&self, request: &ActionRequest) -> Option<A11yActionEvent> {
        translate_action_request(&self.node_targets, request)
    }

    /// Translate an incoming `accesskit::ActionRequest` directly against `state`.
    #[must_use]
    pub fn translate_action_for_state(
        state: &WindowState,
        request: &ActionRequest,
    ) -> Option<A11yActionEvent> {
        let snapshot = build_snapshot(state);
        translate_action_request(&snapshot.targets, request)
    }

    /// Reset stored snapshot state so the next incremental call emits a full tree.
    pub fn reset(&mut self) {
        self.previous_nodes.clear();
        self.previous_root = None;
        self.node_targets.clear();
    }
}

struct Snapshot {
    root_id: NodeId,
    nodes: BTreeMap<NodeId, Node>,
    targets: BTreeMap<NodeId, NodeTarget>,
    focus: NodeId,
}

fn build_snapshot(state: &WindowState) -> Snapshot {
    let mut alloc = NodeIdAllocator::new();
    let mut nodes = BTreeMap::new();
    let mut targets = BTreeMap::new();

    let root_id = alloc.alloc_local(NodeKind::Window, state.id);
    targets.insert(
        root_id,
        NodeTarget::Window {
            window_id: state.id,
        },
    );
    let mut root_children = Vec::new();

    let mut matched_focus: Option<(u8, NodeId)> = None;
    let mut record_focus = |priority: u8, id: NodeId| {
        if matched_focus.is_none_or(|(best, _)| priority > best) {
            matched_focus = Some((priority, id));
        }
    };

    // Workspace navigation subtree
    let nav_id = alloc.alloc_local(NodeKind::WorkspaceNav, state.id);
    let mut ws_ids = Vec::with_capacity(state.workspaces.len());
    for (ws_idx, ws) in state.workspaces.iter().enumerate() {
        let ws_idx_u64 = ws_idx as u64;
        let ws_id = alloc.alloc_path(NodeKind::Workspace, &[state.id, ws_idx_u64, ws.id]);
        targets.insert(
            ws_id,
            NodeTarget::Workspace {
                workspace_id: ws.id,
            },
        );
        if state.focus == FocusTarget::Workspace(ws.id) {
            record_focus(if ws.is_selected { 2 } else { 1 }, ws_id);
        }

        let mut ws_node = Node::new(Role::Group);
        ws_node.set_label(sanitize_label(&ws.name));
        ws_node.set_selected(ws.is_selected);
        ws_node.add_action(Action::Click);
        ws_node.add_action(Action::Focus);

        if !ws.tabs.is_empty() {
            let tablist_id =
                alloc.alloc_path(NodeKind::TabList, &[state.id, ws_idx_u64, ws.id]);
            let mut tab_ids = Vec::with_capacity(ws.tabs.len());
            for (tab_idx, tab) in ws.tabs.iter().enumerate() {
                let tab_idx_u64 = tab_idx as u64;
                let tab_id = alloc.alloc_path(
                    NodeKind::Tab,
                    &[state.id, ws_idx_u64, ws.id, tab_idx_u64, tab.id],
                );
                targets.insert(
                    tab_id,
                    NodeTarget::Tab {
                        workspace_id: ws.id,
                        tab_id: tab.id,
                    },
                );
                if state.focus == FocusTarget::Tab(tab.id) {
                    let prio =
                        u8::from(ws.is_selected) * 2 + u8::from(tab.is_selected) + 1;
                    record_focus(prio, tab_id);
                }

                let mut tab_node = Node::new(Role::Tab);
                tab_node.set_label(sanitize_label(&tab.title));
                tab_node.set_selected(tab.is_selected);
                tab_node.add_action(Action::Click);
                tab_node.add_action(Action::Focus);

                let mut pane_ids = Vec::with_capacity(tab.panes.len());
                for (pane_idx, pane) in tab.panes.iter().enumerate() {
                    let pane_idx_u64 = pane_idx as u64;
                    let pane_id = alloc.alloc_path(
                        NodeKind::Pane,
                        &[
                            state.id,
                            ws_idx_u64,
                            ws.id,
                            tab_idx_u64,
                            tab.id,
                            pane_idx_u64,
                            pane.id,
                        ],
                    );
                    targets.insert(
                        pane_id,
                        NodeTarget::Pane {
                            workspace_id: ws.id,
                            tab_id: tab.id,
                            pane_id: pane.id,
                        },
                    );
                    if state.focus == FocusTarget::Pane(pane.id) {
                        let prio =
                            u8::from(ws.is_selected) * 2 + u8::from(tab.is_selected) + 1;
                        record_focus(prio, pane_id);
                    }

                    let mut pane_node = Node::new(Role::Terminal);
                    pane_node.set_label(sanitize_label(&pane.title));
                    pane_node.set_value(sanitize_pane_text(&pane.visible_text));
                    pane_node.add_action(Action::Focus);
                    pane_node.add_action(Action::ScrollIntoView);
                    nodes.insert(pane_id, pane_node);
                    pane_ids.push(pane_id);
                }
                if !pane_ids.is_empty() {
                    tab_node.set_children(pane_ids);
                }
                nodes.insert(tab_id, tab_node);
                tab_ids.push(tab_id);
            }

            let mut tablist_node = Node::new(Role::TabList);
            tablist_node.set_label(sanitize_label(&format!("{} tabs", ws.name)));
            tablist_node.set_children(tab_ids);
            nodes.insert(tablist_id, tablist_node);
            ws_node.set_children(vec![tablist_id]);
        }

        nodes.insert(ws_id, ws_node);
        ws_ids.push(ws_id);
    }

    let mut nav_node = Node::new(Role::Navigation);
    nav_node.set_label("Workspaces");
    if !ws_ids.is_empty() {
        nav_node.set_children(ws_ids);
    }
    nodes.insert(nav_id, nav_node);
    root_children.push(nav_id);

    // Interactive sidebar controls
    if !state.controls.is_empty() {
        let region_id = alloc.alloc_local(NodeKind::ControlsRegion, state.id);
        let mut ctrl_ids = Vec::with_capacity(state.controls.len());
        for (ctrl_idx, ctrl) in state.controls.iter().enumerate() {
            let ctrl_id = alloc
                .alloc_path(NodeKind::Control, &[state.id, ctrl_idx as u64, ctrl.id]);
            targets.insert(
                ctrl_id,
                NodeTarget::Control {
                    control_id: ctrl.id,
                    is_disabled: ctrl.is_disabled,
                },
            );
            if state.focus == FocusTarget::Control(ctrl.id) && !ctrl.is_disabled {
                record_focus(2, ctrl_id);
            }

            let mut ctrl_node = Node::new(Role::Button);
            ctrl_node.set_label(sanitize_label(&ctrl.label));
            if ctrl.role == ControlRole::ToggleButton {
                ctrl_node.set_toggled(if ctrl.is_pressed {
                    Toggled::True
                } else {
                    Toggled::False
                });
            }
            if ctrl.is_disabled {
                ctrl_node.set_disabled();
            } else {
                ctrl_node.add_action(Action::Click);
                ctrl_node.add_action(Action::Focus);
            }
            nodes.insert(ctrl_id, ctrl_node);
            ctrl_ids.push(ctrl_id);
        }
        let mut region_node = Node::new(Role::Region);
        region_node.set_label("Sidebar Controls");
        region_node.set_children(ctrl_ids);
        nodes.insert(region_id, region_node);
        root_children.push(region_id);
    }

    // Optional command history palette dialog
    if let Some(palette) = state.history_palette.as_ref().filter(|p| p.is_open) {
        let dialog_id = alloc.alloc_local(NodeKind::HistoryDialog, state.id);
        let search_id = alloc.alloc_local(NodeKind::HistorySearchInput, state.id);
        let list_id = alloc.alloc_local(NodeKind::HistoryList, state.id);

        targets.insert(search_id, NodeTarget::HistorySearch);
        if state.focus == FocusTarget::HistorySearch {
            record_focus(2, search_id);
        }

        let mut search_node = Node::new(Role::TextInput);
        search_node.set_label("Search command history");
        search_node.set_value(sanitize_label(&palette.query));
        search_node.add_action(Action::Focus);
        search_node.add_action(Action::SetValue);
        nodes.insert(search_id, search_node);

        let mut item_ids = Vec::with_capacity(palette.items.len());
        for (item_idx, item) in palette.items.iter().enumerate() {
            let item_id = alloc
                .alloc_path(NodeKind::HistoryItem, &[state.id, item_idx as u64, item.id]);
            targets.insert(item_id, NodeTarget::HistoryItem { item_id: item.id });
            if state.focus == FocusTarget::HistoryItem(item.id) {
                record_focus(2, item_id);
            }

            let mut item_node = Node::new(Role::ListItem);
            item_node.set_label(sanitize_label(&item.label));
            item_node.set_value(sanitize_label(&item.command_preview));
            item_node.set_selected(palette.selected_id == Some(item.id));
            item_node.add_action(Action::Click);
            item_node.add_action(Action::Focus);
            nodes.insert(item_id, item_node);
            item_ids.push(item_id);
        }

        let mut list_node = Node::new(Role::List);
        list_node.set_label("History results");
        if !item_ids.is_empty() {
            list_node.set_children(item_ids);
        }
        nodes.insert(list_id, list_node);

        let mut dialog_node = Node::new(Role::Dialog);
        dialog_node.set_label("Command History");
        dialog_node.set_children(vec![search_id, list_id]);
        nodes.insert(dialog_id, dialog_node);
        root_children.push(dialog_id);
    }

    // Optional in-terminal live settings panel dialog
    if let Some(dialog) = state.settings_panel.as_ref() {
        settings::append_settings_dialog(
            state.id,
            dialog,
            state.focus,
            &mut alloc,
            &mut nodes,
            &mut root_children,
            &mut record_focus,
        );
    }

    let mut root_node = Node::new(Role::Window);
    root_node.set_label(sanitize_label(&state.title));
    root_node.add_action(Action::Focus);
    root_node.set_children(root_children);
    nodes.insert(root_id, root_node);

    let focus = match state.focus {
        FocusTarget::Window => root_id,
        _ => matched_focus
            .map(|(_, id)| id)
            .filter(|id| nodes.get(id).is_some_and(|n| !n.is_disabled()))
            .unwrap_or(root_id),
    };

    Snapshot {
        root_id,
        nodes,
        targets,
        focus,
    }
}
