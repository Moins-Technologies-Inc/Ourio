//! TDD tests for OUR-037 Slice C accessibility nodes (`SettingsDialog`,
//! `SettingsSectionTab`, `SettingsFilterInput`, `SettingsItem`).

use accesskit::{NodeId, Role};
use ourio_a11y_keymap::a11y::{
    A11yTreeBuilder, FocusTarget, NodeKind, SettingsDialogNode, SettingsItemNode,
    SettingsSectionTabNode, WindowState, node_id_for, node_id_for_path,
    validate_full_tree_update,
};
use std::collections::BTreeMap;

fn settings_window_state(open: bool) -> WindowState {
    WindowState {
        id: 1,
        title: "Ourio".into(),
        workspaces: vec![],
        controls: vec![],
        history_palette: None,
        settings_panel: Some(SettingsDialogNode {
            is_open: open,
            title: "Ourio Settings".into(),
            filter_query: "atuin".into(),
            sections: vec![
                SettingsSectionTabNode {
                    index: 0,
                    label: "Stack".into(),
                    is_selected: false,
                },
                SettingsSectionTabNode {
                    index: 3,
                    label: "Atuin".into(),
                    is_selected: true,
                },
            ],
            items: vec![
                SettingsItemNode {
                    id: 10,
                    key: "terminal.ourio.atuin.enabled".into(),
                    description: "Enable Atuin history".into(),
                    value: "true".into(),
                    is_sensitive: false,
                    is_read_only: false,
                    is_dirty: true,
                    is_elevated: false,
                    is_selected: true,
                },
                SettingsItemNode {
                    id: 11,
                    key: "terminal.ourio.atuin.sync_token".into(),
                    description: "Sync credential".into(),
                    value: "LEAKED_SECRET_VALUE".into(),
                    is_sensitive: true,
                    is_read_only: true,
                    is_dirty: false,
                    is_elevated: true,
                    is_selected: false,
                },
            ],
            confirm_prompt: None,
            status_banner: None,
        }),
        focus: FocusTarget::SettingsItem(10),
    }
}

#[test]
fn settings_dialog_nodes_validate_and_redact_sensitive_values() {
    let state = settings_window_state(true);
    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);
    validate_full_tree_update(&update).expect("settings dialog tree must be valid");

    let map: BTreeMap<NodeId, _> = update.nodes.into_iter().collect();

    let dialog_id = node_id_for(NodeKind::SettingsDialog, state.id);
    assert_ne!(dialog_id, NodeId(0));
    let dialog = map.get(&dialog_id).expect("SettingsDialog node");
    assert_eq!(dialog.role(), Role::Dialog);

    let filter_id = node_id_for(NodeKind::SettingsFilterInput, state.id);
    assert_ne!(filter_id, NodeId(0));
    let filter = map.get(&filter_id).expect("SettingsFilterInput node");
    assert_eq!(filter.role(), Role::TextInput);
    assert_eq!(filter.value(), Some("atuin"));

    let tab_id = node_id_for_path(NodeKind::SettingsSectionTab, &[state.id, 1, 3]);
    assert_ne!(tab_id, NodeId(0));
    let tab = map.get(&tab_id).expect("SettingsSectionTab node");
    assert_eq!(tab.role(), Role::Tab);
    assert_eq!(tab.is_selected(), Some(true));

    let item_id = node_id_for_path(NodeKind::SettingsItem, &[state.id, 0, 10]);
    assert_ne!(item_id, NodeId(0));
    assert_eq!(update.focus, item_id);
    let item = map.get(&item_id).expect("editable SettingsItem");
    assert_eq!(item.role(), Role::ListItem);
    assert_eq!(item.is_selected(), Some(true));

    let secret_id = node_id_for_path(NodeKind::SettingsItem, &[state.id, 1, 11]);
    assert_ne!(secret_id, NodeId(0));
    let secret_item = map
        .get(&secret_id)
        .expect("read-only sensitive SettingsItem");
    assert_eq!(secret_item.value(), Some("<redacted>"));
    assert!(secret_item.is_read_only());
    // Ensure raw secret never leaks anywhere in the serialized tree
    for node in map.values() {
        assert!(!format!("{node:?}").contains("LEAKED_SECRET_VALUE"));
    }
}

#[test]
fn closed_settings_panel_emits_no_dialog_nodes() {
    let state = settings_window_state(false);
    let builder = A11yTreeBuilder::new();
    let update = builder.build_full_update(&state);
    validate_full_tree_update(&update).expect("closed tree must validate");

    let dialog_id = node_id_for(NodeKind::SettingsDialog, state.id);
    assert!(!update.nodes.iter().any(|(id, _)| *id == dialog_id));
}

#[test]
fn all_16_node_kinds_produce_distinct_nonzero_node_ids() {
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
        NodeKind::SettingsDialog,
        NodeKind::SettingsSectionTab,
        NodeKind::SettingsFilterInput,
        NodeKind::SettingsItem,
    ];
    for local_id in [0_u64, 1_u64] {
        let mut ids = std::collections::BTreeSet::new();
        for kind in kinds {
            let id = node_id_for(kind, local_id);
            assert_ne!(
                id,
                NodeId(0),
                "{kind:?} produced zero NodeId for local_id={local_id}"
            );
            assert!(
                ids.insert(id),
                "{kind:?} collided with another NodeKind for local_id={local_id}"
            );
        }
        assert_eq!(ids.len(), 16);
    }
}
