//! Accessibility nodes for the in-terminal Ourio live settings panel (OUR-037 Slice C).

use accesskit::{Action, Node, NodeId, Role};
use std::collections::BTreeMap;

use super::sanitize::sanitize_label;
use super::{FocusTarget, NodeIdAllocator, NodeKind};

const FORBIDDEN_FILE_SETTING: &str = "terminal.ourio.atuin.sync_token";

/// One section tab inside the settings panel dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsSectionTabNode {
    /// Zero-based section index (`0..8`).
    pub index: usize,
    /// Human-readable section tab label.
    pub label: String,
    /// Whether this section tab is currently selected.
    pub is_selected: bool,
}

/// One setting row inside the settings panel dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsItemNode {
    /// Stable application-assigned item identifier.
    pub id: u64,
    /// Canonical setting key path (for example `terminal.ourio.ui.sidebar_width_px`).
    pub key: String,
    /// Human-readable setting description.
    pub description: String,
    /// Display value (automatically redacted to `"<redacted>"` when sensitive).
    pub value: String,
    /// Whether the setting holds sensitive/credential material.
    pub is_sensitive: bool,
    /// Whether the setting is read-only in the panel (for example `atuin.sync_token`).
    pub is_read_only: bool,
    /// Whether the setting has an unsaved staged edit.
    pub is_dirty: bool,
    /// Whether the setting has elevated security impact.
    pub is_elevated: bool,
    /// Whether this row is currently selected.
    pub is_selected: bool,
}

/// Modal in-terminal settings panel dialog state for AccessKit tree generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsDialogNode {
    /// Whether the settings dialog is currently open.
    pub is_open: bool,
    /// Dialog title (for example `"Ourio Settings"`).
    pub title: String,
    /// Current filter input query text.
    pub filter_query: String,
    /// Section tabs in display order.
    pub sections: Vec<SettingsSectionTabNode>,
    /// Visible setting items in display order.
    pub items: Vec<SettingsItemNode>,
    /// Optional elevated confirmation prompt message.
    pub confirm_prompt: Option<String>,
    /// Optional status, error, or external-change banner text.
    pub status_banner: Option<String>,
}

/// Returns the redacted display value for a [`SettingsItemNode`].
///
/// Any sensitive item or `terminal.ourio.atuin.sync_token` is always replaced
/// with `"<redacted>"`.
#[must_use]
pub fn redacted_item_value(item: &SettingsItemNode) -> String {
    if item.is_sensitive || item.key == FORBIDDEN_FILE_SETTING {
        "<redacted>".to_owned()
    } else {
        sanitize_label(&item.value)
    }
}

/// Appends the `SettingsDialog` subtree to `nodes` and `root_children` when
/// `dialog.is_open` is `true`.
pub(super) fn append_settings_dialog(
    window_id: u64,
    dialog: &SettingsDialogNode,
    focus: FocusTarget,
    alloc: &mut NodeIdAllocator,
    nodes: &mut BTreeMap<NodeId, Node>,
    root_children: &mut Vec<NodeId>,
    record_focus: &mut impl FnMut(u8, NodeId),
) {
    if !dialog.is_open {
        return;
    }

    let dialog_id = alloc.alloc_local(NodeKind::SettingsDialog, window_id);
    let filter_id = alloc.alloc_local(NodeKind::SettingsFilterInput, window_id);

    if focus == FocusTarget::SettingsFilterInput {
        record_focus(3, filter_id);
    }

    let mut filter_node = Node::new(Role::TextInput);
    filter_node.set_label("Filter settings");
    filter_node.set_value(sanitize_label(&dialog.filter_query));
    filter_node.add_action(Action::Focus);
    filter_node.add_action(Action::SetValue);
    nodes.insert(filter_id, filter_node);

    let mut dialog_children =
        Vec::with_capacity(1 + dialog.sections.len() + dialog.items.len());
    dialog_children.push(filter_id);

    for (tab_pos, tab) in dialog.sections.iter().enumerate() {
        let tab_id = alloc.alloc_path(
            NodeKind::SettingsSectionTab,
            &[window_id, tab_pos as u64, tab.index as u64],
        );
        if focus == FocusTarget::SettingsSectionTab(tab.index) {
            record_focus(3, tab_id);
        }
        let mut tab_node = Node::new(Role::Tab);
        tab_node.set_label(sanitize_label(&tab.label));
        tab_node.set_selected(tab.is_selected);
        tab_node.add_action(Action::Focus);
        tab_node.add_action(Action::Click);
        nodes.insert(tab_id, tab_node);
        dialog_children.push(tab_id);
    }

    for (item_pos, item) in dialog.items.iter().enumerate() {
        let item_id = alloc.alloc_path(
            NodeKind::SettingsItem,
            &[window_id, item_pos as u64, item.id],
        );
        if focus == FocusTarget::SettingsItem(item.id) {
            record_focus(3, item_id);
        }
        let is_read_only = item.is_read_only || item.key == FORBIDDEN_FILE_SETTING;
        let mut item_node = Node::new(Role::ListItem);
        let mut label = sanitize_label(&item.key);
        if item.is_dirty {
            label.push_str(" (modified)");
        }
        if item.is_elevated {
            label.push_str(" [elevated]");
        }
        if is_read_only {
            label.push_str(" [read-only]");
        }
        item_node.set_label(label);
        item_node.set_description(sanitize_label(&item.description));
        item_node.set_value(redacted_item_value(item));
        item_node.set_selected(item.is_selected);
        item_node.add_action(Action::Focus);
        if is_read_only {
            item_node.set_read_only();
        } else {
            item_node.add_action(Action::Click);
        }
        nodes.insert(item_id, item_node);
        dialog_children.push(item_id);
    }

    let mut dialog_node = Node::new(Role::Dialog);
    dialog_node.set_label(sanitize_label(&dialog.title));
    if let Some(prompt) = dialog.confirm_prompt.as_deref() {
        dialog_node.set_description(sanitize_label(prompt));
        if focus == FocusTarget::SettingsConfirmDialog {
            record_focus(3, dialog_id);
        }
    } else if let Some(banner) = dialog.status_banner.as_deref() {
        dialog_node.set_description(sanitize_label(banner));
    }
    dialog_node.set_children(dialog_children);
    nodes.insert(dialog_id, dialog_node);
    root_children.push(dialog_id);
}
