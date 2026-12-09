//! Structural validator for full AccessKit `TreeUpdate` snapshots.

use accesskit::{Node, NodeId, TreeUpdate};
use std::collections::{BTreeMap, BTreeSet};

/// Structural validation errors for a generated `TreeUpdate`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TreeValidationError {
    /// A node or focus field used the reserved `NodeId(0)`.
    #[error("reserved NodeId(0) used in tree update")]
    ReservedZeroNodeId,
    /// A `NodeId` appeared more than once in `TreeUpdate::nodes`.
    #[error("duplicate NodeId({}) in tree update", .0.0)]
    DuplicateNodeId(NodeId),
    /// A parent referenced a child `NodeId` not present in the full update.
    #[error("parent NodeId({}) references missing child NodeId({})", parent.0, child.0)]
    MissingChildNode {
        /// Parent node referencing the missing child.
        parent: NodeId,
        /// Missing child identifier.
        child: NodeId,
    },
    /// `TreeUpdate::focus` is not present in the full update.
    #[error("focus NodeId({}) not found in tree update", .0.0)]
    MissingFocusNode(NodeId),
    /// Full update is missing `TreeUpdate::tree` or its root is absent from `nodes`.
    #[error("tree update missing root tree info or root node")]
    MissingRootNode,
    /// The tree root was referenced as a child of another node.
    #[error("root node referenced as child of NodeId({})", parent.0)]
    RootAsChild {
        /// Parent node that referenced the root as a child.
        parent: NodeId,
    },
    /// A cycle was detected while traversing from the root node.
    #[error("cycle detected from NodeId({}) to ancestor NodeId({})", parent.0, child.0)]
    CycleDetected {
        /// Parent node with back-edge.
        parent: NodeId,
        /// Ancestor node creating the cycle.
        child: NodeId,
    },
    /// A parent listed the same child `NodeId` more than once.
    #[error("parent NodeId({}) lists duplicate child NodeId({})", parent.0, child.0)]
    DuplicateChildEdge {
        /// Parent node with duplicate child edge.
        parent: NodeId,
        /// Duplicated child identifier.
        child: NodeId,
    },
    /// A non-root node is referenced by more than one parent.
    #[error("child NodeId({}) has multiple parents (second parent NodeId({}))", child.0, second_parent.0)]
    MultipleParents {
        /// Child node with multiple parents.
        child: NodeId,
        /// Second parent referencing the child.
        second_parent: NodeId,
    },
    /// A node present in `TreeUpdate::nodes` is unreachable from `tree.root`.
    #[error("unreachable orphan NodeId({}) in tree update", .0.0)]
    OrphanNode(NodeId),
}

/// Validate structural invariants of a full `TreeUpdate`.
///
/// Verifies that:
/// - `TreeUpdate::tree` is present and its `root` is non-zero and present in `nodes`.
/// - `TreeUpdate::focus` is non-zero and present in `nodes`.
/// - Every `NodeId` in `nodes` is non-zero and unique.
/// - Traversing from `tree.root` finds no missing children, no `NodeId(0)` children,
///   no cycles, no root-as-child edges, no duplicate child edges, and no multi-parent nodes.
/// - Every node in `nodes` is reachable from `tree.root` (no orphan nodes).
///
/// # Example
///
/// ```
/// use ourio_a11y_keymap::a11y::{
///     A11yTreeBuilder, FocusTarget, WindowState, validate_full_tree_update,
/// };
///
/// let state = WindowState {
///     id: 1,
///     title: "Ourio".into(),
///     workspaces: Vec::new(),
///     controls: Vec::new(),
///     history_palette: None,
///     settings_panel: None,
///     focus: FocusTarget::Window,
/// };
/// let update = A11yTreeBuilder::new().build_full_update(&state);
/// assert!(validate_full_tree_update(&update).is_ok());
/// ```
pub fn validate_full_tree_update(update: &TreeUpdate) -> Result<(), TreeValidationError> {
    let result = validate_inner(update);
    match &result {
        Ok(()) => {
            tracing::debug!(
                node_count = update.nodes.len(),
                focus_id = update.focus.0,
                "validated accessibility tree update"
            );
        }
        Err(err) => {
            tracing::warn!(
                error = ?err,
                node_count = update.nodes.len(),
                "accessibility tree validation failed"
            );
        }
    }
    result
}

fn validate_inner(update: &TreeUpdate) -> Result<(), TreeValidationError> {
    let Some(tree_info) = update.tree.as_ref() else {
        return Err(TreeValidationError::MissingRootNode);
    };
    let root_id = tree_info.root;
    if root_id == NodeId(0) || update.focus == NodeId(0) {
        return Err(TreeValidationError::ReservedZeroNodeId);
    }

    let mut nodes_map: BTreeMap<NodeId, &Node> = BTreeMap::new();
    for (id, node) in &update.nodes {
        if *id == NodeId(0) {
            return Err(TreeValidationError::ReservedZeroNodeId);
        }
        if nodes_map.insert(*id, node).is_some() {
            return Err(TreeValidationError::DuplicateNodeId(*id));
        }
    }

    if !nodes_map.contains_key(&root_id) {
        return Err(TreeValidationError::MissingRootNode);
    }
    if !nodes_map.contains_key(&update.focus) {
        return Err(TreeValidationError::MissingFocusNode(update.focus));
    }

    let mut visited: BTreeSet<NodeId> = BTreeSet::new();
    let mut on_path: BTreeSet<NodeId> = BTreeSet::new();
    let mut stack: Vec<(NodeId, usize, BTreeSet<NodeId>)> = Vec::new();

    visited.insert(root_id);
    on_path.insert(root_id);
    stack.push((root_id, 0, BTreeSet::new()));

    while let Some((parent_id, next_idx, mut seen_in_parent)) = stack.pop() {
        let Some(parent_node) = nodes_map.get(&parent_id).copied() else {
            return Err(TreeValidationError::MissingRootNode);
        };
        let children = parent_node.children();
        let Some(&child_id) = children.get(next_idx) else {
            on_path.remove(&parent_id);
            continue;
        };

        if child_id == NodeId(0) {
            return Err(TreeValidationError::ReservedZeroNodeId);
        }
        if !nodes_map.contains_key(&child_id) {
            return Err(TreeValidationError::MissingChildNode {
                parent: parent_id,
                child: child_id,
            });
        }
        if child_id == parent_id {
            return Err(TreeValidationError::CycleDetected {
                parent: parent_id,
                child: child_id,
            });
        }
        if child_id == root_id {
            return Err(TreeValidationError::RootAsChild { parent: parent_id });
        }
        if on_path.contains(&child_id) {
            return Err(TreeValidationError::CycleDetected {
                parent: parent_id,
                child: child_id,
            });
        }
        if !seen_in_parent.insert(child_id) {
            return Err(TreeValidationError::DuplicateChildEdge {
                parent: parent_id,
                child: child_id,
            });
        }
        if !visited.insert(child_id) {
            return Err(TreeValidationError::MultipleParents {
                child: child_id,
                second_parent: parent_id,
            });
        }

        stack.push((parent_id, next_idx + 1, seen_in_parent));
        on_path.insert(child_id);
        stack.push((child_id, 0, BTreeSet::new()));
    }

    if visited.len() != nodes_map.len()
        && let Some(&orphan_id) = nodes_map.keys().find(|id| !visited.contains(id))
    {
        return Err(TreeValidationError::OrphanNode(orphan_id));
    }

    Ok(())
}
