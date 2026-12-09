//! Integration tests for the Linux AccessKit accessibility tree builder and AT-SPI adapter.

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler,
    DeactivationHandler, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate,
};
use ourio_a11y_keymap::a11y::{
    A11yActionEvent, A11yActionSink, A11yStateProvider, A11yTreeBuilder, AtSpiAdapter,
    ControlNode, ControlRole, FocusTarget, HistoryEntryNode, HistoryPaletteNode,
    MAX_LABEL_CHARS, MAX_PANE_TEXT_CHARS, NodeKind, PaneNode, TabNode,
    TreeValidationError, WindowState, WorkspaceNode, node_id_for, node_id_for_path,
    sanitize_label, sanitize_pane_text, validate_full_tree_update,
};
use std::collections::{BTreeMap, BTreeSet};

fn sample_window_state() -> WindowState {
    WindowState {
        id: 1,
        title: "Ourio Terminal".into(),
        workspaces: vec![
            WorkspaceNode {
                id: 10,
                name: "Backend".into(),
                is_selected: true,
                tabs: vec![
                    TabNode {
                        id: 100,
                        title: "API Server".into(),
                        is_selected: true,
                        panes: vec![PaneNode {
                            id: 1000,
                            title: "zsh - cargo run".into(),
                            visible_text: "Listening on 127.0.0.1:8080\nReady.".into(),
                        }],
                    },
                    TabNode {
                        id: 101,
                        title: "Logs".into(),
                        is_selected: false,
                        panes: vec![PaneNode {
                            id: 1001,
                            title: "tail".into(),
                            visible_text: "INFO started".into(),
                        }],
                    },
                ],
            },
            WorkspaceNode {
                id: 11,
                name: "Docs".into(),
                is_selected: false,
                tabs: Vec::new(),
            },
        ],
        controls: vec![
            ControlNode {
                id: 50,
                label: "New Tab".into(),
                role: ControlRole::Button,
                is_pressed: false,
                is_disabled: false,
            },
            ControlNode {
                id: 51,
                label: "Toggle Sidebar".into(),
                role: ControlRole::ToggleButton,
                is_pressed: true,
                is_disabled: false,
            },
        ],
        history_palette: None,
        settings_panel: None,
        focus: FocusTarget::Pane(1000),
    }
}

#[test]
fn full_tree_contains_window_workspaces_tabs_panes_controls_and_valid_invariants() {
    let state = sample_window_state();
    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);

    validate_full_tree_update(&update)
        .expect("full tree update must pass structural validation");

    let tree = update
        .tree
        .as_ref()
        .expect("full update must include TreeInfo");
    let root_id = node_id_for(NodeKind::Window, state.id);
    assert_eq!(tree.root, root_id);
    assert_ne!(root_id, NodeId(0));

    let map: BTreeMap<NodeId, _> = update.nodes.iter().map(|(id, n)| (*id, n)).collect();
    assert_eq!(map.len(), update.nodes.len(), "NodeIds must be unique");

    let root = map.get(&root_id).expect("root window node present");
    assert_eq!(root.role(), Role::Window);
    assert_eq!(root.label(), Some("Ourio Terminal"));

    let nav_id = node_id_for(NodeKind::WorkspaceNav, state.id);
    let nav = map.get(&nav_id).expect("workspace navigation present");
    assert_eq!(nav.role(), Role::Navigation);

    let ws_id = node_id_for_path(NodeKind::Workspace, &[1, 0, 10]);
    let ws = map.get(&ws_id).expect("workspace node present");
    assert_eq!(ws.label(), Some("Backend"));
    assert_eq!(ws.is_selected(), Some(true));
    assert!(ws.supports_action(Action::Click));
    assert!(ws.supports_action(Action::Focus));

    let tablist_id = node_id_for_path(NodeKind::TabList, &[1, 0, 10]);
    let tablist = map.get(&tablist_id).expect("tablist present");
    assert_eq!(tablist.role(), Role::TabList);

    let tab_id = node_id_for_path(NodeKind::Tab, &[1, 0, 10, 0, 100]);
    let tab = map.get(&tab_id).expect("tab node present");
    assert_eq!(tab.role(), Role::Tab);
    assert_eq!(tab.label(), Some("API Server"));
    assert_eq!(tab.is_selected(), Some(true));
    assert!(tab.supports_action(Action::Click));

    let pane_id = node_id_for_path(NodeKind::Pane, &[1, 0, 10, 0, 100, 0, 1000]);
    let pane = map.get(&pane_id).expect("pane node present");
    assert_eq!(pane.role(), Role::Terminal);
    assert_eq!(pane.label(), Some("zsh - cargo run"));
    assert_eq!(pane.value(), Some("Listening on 127.0.0.1:8080\nReady."));
    assert!(pane.supports_action(Action::Focus));
    assert!(pane.supports_action(Action::ScrollIntoView));
    assert_eq!(update.focus, pane_id);

    let btn_id = node_id_for_path(NodeKind::Control, &[1, 0, 50]);
    let btn = map.get(&btn_id).expect("sidebar button present");
    assert_eq!(btn.role(), Role::Button);
    assert_eq!(btn.label(), Some("New Tab"));
    assert!(btn.supports_action(Action::Click));
}

#[test]
fn node_id_allocation_is_deterministic_non_zero_and_collision_free() {
    let kinds = [
        NodeKind::Window,
        NodeKind::WorkspaceNav,
        NodeKind::Workspace,
        NodeKind::TabList,
        NodeKind::Tab,
        NodeKind::Pane,
        NodeKind::ControlsRegion,
        NodeKind::Control,
        NodeKind::HistoryDialog,
        NodeKind::HistorySearchInput,
        NodeKind::HistoryList,
        NodeKind::HistoryItem,
    ];
    let mut seen = BTreeSet::new();
    for kind in kinds {
        for local in [0_u64, 1, 42, u64::MAX] {
            let id = node_id_for(kind, local);
            assert_ne!(id, NodeId(0), "NodeId(0) is reserved");
            assert_eq!(id, node_id_for(kind, local), "NodeId must be deterministic");
            assert!(
                seen.insert(id),
                "NodeId collision for kind={kind:?}, local={local}"
            );
        }
    }
}

#[test]
fn missing_focus_target_falls_back_to_root_window() {
    let mut state = sample_window_state();
    state.focus = FocusTarget::Pane(999_999);

    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);

    validate_full_tree_update(&update).expect("fallback focus must keep tree valid");
    assert_eq!(update.focus, node_id_for(NodeKind::Window, state.id));
}

#[test]
fn history_palette_dialog_and_list_items_are_exposed_when_open() {
    let mut state = sample_window_state();
    state.history_palette = Some(HistoryPaletteNode {
        is_open: true,
        query: "cargo test".into(),
        items: vec![
            HistoryEntryNode {
                id: 700,
                label: "Run workspace tests".into(),
                command_preview: "cargo test --locked".into(),
            },
            HistoryEntryNode {
                id: 701,
                label: "Check clippy".into(),
                command_preview: "cargo clippy -- -D warnings".into(),
            },
        ],
        selected_id: Some(700),
    });
    state.focus = FocusTarget::HistorySearch;

    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);
    validate_full_tree_update(&update)
        .expect("tree with open history palette must be valid");

    let map: BTreeMap<NodeId, _> = update.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let dialog_id = node_id_for(NodeKind::HistoryDialog, state.id);
    let search_id = node_id_for(NodeKind::HistorySearchInput, state.id);
    let list_id = node_id_for(NodeKind::HistoryList, state.id);
    let item_id = node_id_for_path(NodeKind::HistoryItem, &[1, 0, 700]);

    assert_eq!(map.get(&dialog_id).expect("dialog").role(), Role::Dialog);
    let search = map.get(&search_id).expect("search input");
    assert_eq!(search.role(), Role::TextInput);
    assert_eq!(search.value(), Some("cargo test"));
    assert_eq!(update.focus, search_id);

    assert_eq!(map.get(&list_id).expect("list").role(), Role::List);
    let item = map.get(&item_id).expect("list item");
    assert_eq!(item.role(), Role::ListItem);
    assert_eq!(item.is_selected(), Some(true));
}

#[test]
fn sanitization_strips_c0_c1_del_bidi_controls_and_bounds_huge_scrollback() {
    let dirty_label =
        "Tab\u{0000}\u{0007}\u{001B}[31m\u{007F}\u{009B}A\u{202E}evil\u{2066}ok\nline2";
    let clean_label = sanitize_label(dirty_label);
    assert!(!clean_label.contains('\u{0000}'));
    assert!(!clean_label.contains('\u{001B}'));
    assert!(!clean_label.contains('\u{007F}'));
    assert!(!clean_label.contains('\u{009B}'));
    assert!(!clean_label.contains('\u{202E}'));
    assert!(!clean_label.contains('\u{2066}'));
    assert!(!clean_label.contains('\n'));
    assert!(clean_label.contains("Tab"));
    assert!(clean_label.contains("evilok"));

    let huge_label = "é".repeat(MAX_LABEL_CHARS + 500);
    assert_eq!(sanitize_label(&huge_label).chars().count(), MAX_LABEL_CHARS);

    let huge_scrollback = "x\n".repeat(MAX_PANE_TEXT_CHARS);
    let clean_text = sanitize_pane_text(&huge_scrollback);
    assert_eq!(clean_text.chars().count(), MAX_PANE_TEXT_CHARS);
    assert!(clean_text.contains('\n'), "pane text preserves newlines");
}

#[test]
fn incremental_update_emits_only_changed_nodes_after_initial_snapshot() {
    let mut state = sample_window_state();
    let mut builder = A11yTreeBuilder::new();
    let pane_id = node_id_for_path(NodeKind::Pane, &[1, 0, 10, 0, 100, 0, 1000]);

    let first = builder.build_incremental_update(&state);
    validate_full_tree_update(&first)
        .expect("first incremental update is a full valid tree");
    let initial_count = first.nodes.len();
    assert!(initial_count > 5);

    // Identical state -> zero nodes emitted, tree is None, focus preserved.
    let noop = builder.build_incremental_update(&state);
    assert!(noop.tree.is_none());
    assert!(noop.nodes.is_empty());
    assert_eq!(noop.focus, pane_id);

    // Mutate only pane visible text -> only that single pane node is emitted.
    state.workspaces[0].tabs[0].panes[0].visible_text = "Updated output".into();
    let delta = builder.build_incremental_update(&state);
    assert!(delta.tree.is_none());
    assert_eq!(delta.nodes.len(), 1);
    assert_eq!(delta.nodes[0].0, pane_id);
    assert_eq!(delta.nodes[0].1.value(), Some("Updated output"));

    // Reset forces a full snapshot again.
    builder.reset();
    let full_again = builder.build_incremental_update(&state);
    assert!(full_again.tree.is_some());
    assert_eq!(full_again.nodes.len(), initial_count);
}

#[test]
fn disabled_and_toggle_controls_expose_expected_states_and_actions() {
    let mut state = sample_window_state();
    state.controls.push(ControlNode {
        id: 52,
        label: "Disabled Action".into(),
        role: ControlRole::Button,
        is_pressed: false,
        is_disabled: true,
    });

    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);
    validate_full_tree_update(&update).expect("valid tree");

    let map: BTreeMap<NodeId, _> = update.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let toggle = map
        .get(&node_id_for_path(NodeKind::Control, &[1, 1, 51]))
        .expect("toggle button");
    assert_eq!(toggle.toggled(), Some(accesskit::Toggled::True));

    let disabled = map
        .get(&node_id_for_path(NodeKind::Control, &[1, 2, 52]))
        .expect("disabled button");
    assert!(disabled.is_disabled());
    assert!(!disabled.supports_action(Action::Click));
}

#[test]
fn validator_catches_zero_node_id_duplicates_and_dangling_children() {
    let zero_update = TreeUpdate {
        nodes: vec![(NodeId(0), Node::new(Role::Window))],
        tree: Some(TreeInfo::new(NodeId(0))),
        tree_id: TreeId::ROOT,
        focus: NodeId(0),
    };
    assert_eq!(
        validate_full_tree_update(&zero_update),
        Err(TreeValidationError::ReservedZeroNodeId)
    );

    let root_id = node_id_for(NodeKind::Window, 1);
    let missing_child_id = node_id_for(NodeKind::Pane, 99);
    let mut root = Node::new(Role::Window);
    root.set_children(vec![missing_child_id]);
    let dangling = TreeUpdate {
        nodes: vec![(root_id, root)],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    assert_eq!(
        validate_full_tree_update(&dangling),
        Err(TreeValidationError::MissingChildNode {
            parent: root_id,
            child: missing_child_id,
        })
    );
}

#[test]
fn multi_workspace_colliding_tab_and_pane_ids_produce_distinct_valid_nodes() {
    let state = WindowState {
        id: 1,
        title: "Ourio".into(),
        workspaces: vec![
            WorkspaceNode {
                id: 10,
                name: "WS A".into(),
                is_selected: true,
                tabs: vec![TabNode {
                    id: 1,
                    title: "Tab A1".into(),
                    is_selected: true,
                    panes: vec![PaneNode {
                        id: 1,
                        title: "Pane A1".into(),
                        visible_text: "from A".into(),
                    }],
                }],
            },
            WorkspaceNode {
                id: 11,
                name: "WS B".into(),
                is_selected: false,
                tabs: vec![TabNode {
                    id: 1,
                    title: "Tab B1".into(),
                    is_selected: true,
                    panes: vec![PaneNode {
                        id: 1,
                        title: "Pane B1".into(),
                        visible_text: "from B".into(),
                    }],
                }],
            },
        ],
        controls: Vec::new(),
        history_palette: None,
        settings_panel: None,
        focus: FocusTarget::Pane(1),
    };

    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);
    validate_full_tree_update(&update)
        .expect("colliding tab/pane IDs across workspaces must stay valid");

    let tab_nodes: Vec<_> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Tab)
        .collect();
    let pane_nodes: Vec<_> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Terminal)
        .collect();
    assert_eq!(
        tab_nodes.len(),
        2,
        "both workspaces' Tab(1) nodes must exist"
    );
    assert_eq!(
        pane_nodes.len(),
        2,
        "both workspaces' Pane(1) nodes must exist"
    );
    // Focus prefers the selected workspace's Pane(1)
    assert_eq!(
        update.focus,
        node_id_for_path(NodeKind::Pane, &[1, 0, 10, 0, 1, 0, 1])
    );
}

#[test]
fn validator_rejects_shared_child_duplicate_edge_cycles_root_as_child_and_orphans() {
    let root_id = node_id_for(NodeKind::Window, 1);
    let a_id = node_id_for(NodeKind::Workspace, 1);
    let b_id = node_id_for(NodeKind::Workspace, 2);
    let shared_id = node_id_for(NodeKind::Tab, 1);

    // Shared child (two parents referencing same child)
    let mut root = Node::new(Role::Window);
    root.set_children(vec![a_id, b_id]);
    let mut a = Node::new(Role::Group);
    a.set_children(vec![shared_id]);
    let mut b = Node::new(Role::Group);
    b.set_children(vec![shared_id]);
    let shared = Node::new(Role::Tab);
    let shared_update = TreeUpdate {
        nodes: vec![(root_id, root), (a_id, a), (b_id, b), (shared_id, shared)],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    assert_eq!(
        validate_full_tree_update(&shared_update),
        Err(TreeValidationError::MultipleParents {
            child: shared_id,
            second_parent: b_id,
        })
    );

    // Duplicate child edge within same parent
    let mut root = Node::new(Role::Window);
    root.set_children(vec![a_id, a_id]);
    let dup_edge = TreeUpdate {
        nodes: vec![(root_id, root), (a_id, Node::new(Role::Group))],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    assert_eq!(
        validate_full_tree_update(&dup_edge),
        Err(TreeValidationError::DuplicateChildEdge {
            parent: root_id,
            child: a_id,
        })
    );

    // Self-cycle (A -> A)
    let mut root = Node::new(Role::Window);
    root.set_children(vec![a_id]);
    let mut a = Node::new(Role::Group);
    a.set_children(vec![a_id]);
    let self_cycle = TreeUpdate {
        nodes: vec![(root_id, root), (a_id, a)],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    assert_eq!(
        validate_full_tree_update(&self_cycle),
        Err(TreeValidationError::CycleDetected {
            parent: a_id,
            child: a_id,
        })
    );

    // Mutual cycle (A -> B -> A)
    let mut root = Node::new(Role::Window);
    root.set_children(vec![a_id]);
    let mut a = Node::new(Role::Group);
    a.set_children(vec![b_id]);
    let mut b = Node::new(Role::Group);
    b.set_children(vec![a_id]);
    let mutual_cycle = TreeUpdate {
        nodes: vec![(root_id, root), (a_id, a), (b_id, b)],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    assert_eq!(
        validate_full_tree_update(&mutual_cycle),
        Err(TreeValidationError::CycleDetected {
            parent: b_id,
            child: a_id,
        })
    );

    // Root as child (A -> root)
    let mut root = Node::new(Role::Window);
    root.set_children(vec![a_id]);
    let mut a = Node::new(Role::Group);
    a.set_children(vec![root_id]);
    let root_as_child = TreeUpdate {
        nodes: vec![(root_id, root), (a_id, a)],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    assert_eq!(
        validate_full_tree_update(&root_as_child),
        Err(TreeValidationError::RootAsChild { parent: a_id })
    );

    // Unreachable orphan node
    let root = Node::new(Role::Window);
    let orphan = Node::new(Role::Group);
    let orphan_update = TreeUpdate {
        nodes: vec![(root_id, root), (a_id, orphan)],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    assert_eq!(
        validate_full_tree_update(&orphan_update),
        Err(TreeValidationError::OrphanNode(a_id))
    );
}

#[test]
fn disabled_control_focus_target_falls_back_to_root_window() {
    let mut state = sample_window_state();
    state.controls.push(ControlNode {
        id: 52,
        label: "Disabled Action".into(),
        role: ControlRole::Button,
        is_pressed: false,
        is_disabled: true,
    });
    state.focus = FocusTarget::Control(52);

    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);
    validate_full_tree_update(&update).expect("tree must remain valid");
    assert_eq!(
        update.focus,
        node_id_for(NodeKind::Window, state.id),
        "focus on disabled control must fall back to root window"
    );
}

#[test]
fn sanitization_strips_csi_osc_sequences_and_keeps_trailing_pane_text() {
    let ansi = "Hello \x1b[31;1mRed\x1b[0m \x1b]0;Window Title\x07World\x1b]8;;https://example.com\x1b\\Link";
    let clean = sanitize_label(ansi);
    assert_eq!(clean, "Hello Red WorldLink");

    let mut huge = "a".repeat(MAX_PANE_TEXT_CHARS + 500);
    huge.push_str("TAIL_MARKER");
    let clean_pane = sanitize_pane_text(&huge);
    assert_eq!(clean_pane.chars().count(), MAX_PANE_TEXT_CHARS);
    assert!(
        clean_pane.ends_with("TAIL_MARKER"),
        "oversized pane text must retain trailing characters"
    );
}

struct TestProvider(WindowState);
impl A11yStateProvider for TestProvider {
    fn snapshot_state(&self) -> WindowState {
        self.0.clone()
    }
}

struct RecordingSink(Vec<A11yActionEvent>);
impl A11yActionSink for RecordingSink {
    fn handle_action(&mut self, event: A11yActionEvent) {
        self.0.push(event);
    }
}

#[test]
fn at_spi_adapter_activates_dispatches_typed_actions_and_deactivates() {
    let mut state = sample_window_state();
    state.controls.push(ControlNode {
        id: 52,
        label: "Disabled".into(),
        role: ControlRole::Button,
        is_pressed: false,
        is_disabled: true,
    });
    state.history_palette = Some(HistoryPaletteNode {
        is_open: true,
        query: String::new(),
        items: vec![HistoryEntryNode {
            id: 700,
            label: "Test".into(),
            command_preview: "cargo test".into(),
        }],
        selected_id: None,
    });

    let mut adapter = AtSpiAdapter::new(TestProvider(state), RecordingSink(Vec::new()));
    assert!(!adapter.is_active());
    assert!(adapter.update_if_active().is_none());

    let initial = adapter
        .request_initial_tree()
        .expect("initial tree must be produced on activation");
    validate_full_tree_update(&initial).expect("initial tree must be valid");
    assert!(adapter.is_active());

    // Click workspace, focus tab, scroll pane, click enabled control, ignore disabled control, set query
    let ws_id = node_id_for_path(NodeKind::Workspace, &[1, 0, 10]);
    let tab_id = node_id_for_path(NodeKind::Tab, &[1, 0, 10, 0, 100]);
    let pane_id = node_id_for_path(NodeKind::Pane, &[1, 0, 10, 0, 100, 0, 1000]);
    let enabled_ctrl_id = node_id_for_path(NodeKind::Control, &[1, 0, 50]);
    let disabled_ctrl_id = node_id_for_path(NodeKind::Control, &[1, 2, 52]);
    let search_id = node_id_for(NodeKind::HistorySearchInput, 1);
    let item_id = node_id_for_path(NodeKind::HistoryItem, &[1, 0, 700]);

    for req in [
        ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: ws_id,
            data: None,
        },
        ActionRequest {
            action: Action::Focus,
            target_tree: TreeId::ROOT,
            target_node: tab_id,
            data: None,
        },
        ActionRequest {
            action: Action::ScrollIntoView,
            target_tree: TreeId::ROOT,
            target_node: pane_id,
            data: None,
        },
        ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: enabled_ctrl_id,
            data: None,
        },
        ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: disabled_ctrl_id,
            data: None,
        },
        ActionRequest {
            action: Action::SetValue,
            target_tree: TreeId::ROOT,
            target_node: search_id,
            data: Some(ActionData::Value("git \x1b[31mstatus\x1b[0m".into())),
        },
        ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: item_id,
            data: None,
        },
    ] {
        adapter.do_action(req);
    }

    assert_eq!(
        adapter.sink().0,
        vec![
            A11yActionEvent::ActivateWorkspace { workspace_id: 10 },
            A11yActionEvent::FocusTab {
                workspace_id: 10,
                tab_id: 100,
            },
            A11yActionEvent::ScrollPaneIntoView {
                workspace_id: 10,
                tab_id: 100,
                pane_id: 1000,
            },
            A11yActionEvent::ActivateControl { control_id: 50 },
            A11yActionEvent::SetHistoryQuery {
                query: "git status".into(),
            },
            A11yActionEvent::ActivateHistoryItem { item_id: 700 },
        ]
    );

    let delta = adapter
        .update_if_active()
        .expect("active adapter emits incremental update");
    assert!(delta.tree.is_none());
    assert!(delta.nodes.is_empty());

    adapter.deactivate_accessibility();
    assert!(!adapter.is_active());
    assert!(adapter.update_if_active().is_none());
}

#[test]
fn sanitization_strips_iso2022_and_two_byte_esc_sequences() {
    let label = "Hello \x1b(BWorld\x1b)0 \x1b=OK\x1b7!\x1b8";
    assert_eq!(sanitize_label(label), "Hello World OK!");

    let pane = "Line1\x1b(B\nLine2\x1b>end";
    assert_eq!(sanitize_pane_text(pane), "Line1\nLine2end");
}
