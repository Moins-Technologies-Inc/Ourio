//! Typed AccessKit action dispatch and AT-SPI activation/action bridge traits.

use super::sanitize::sanitize_label;
use super::{A11yTreeBuilder, WindowState};
use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler,
    DeactivationHandler, NodeId, TreeId, TreeUpdate,
};
use std::collections::BTreeMap;

/// Semantic target metadata bound to an allocated `NodeId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeTarget {
    Window {
        window_id: u64,
    },
    Workspace {
        workspace_id: u64,
    },
    Tab {
        workspace_id: u64,
        tab_id: u64,
    },
    Pane {
        workspace_id: u64,
        tab_id: u64,
        pane_id: u64,
    },
    Control {
        control_id: u64,
        is_disabled: bool,
    },
    HistorySearch,
    HistoryItem {
        item_id: u64,
    },
}

/// Typed Ourio UI action produced from an incoming `accesskit::ActionRequest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum A11yActionEvent {
    /// Focus the root Ourio window.
    FocusWindow {
        /// Application window identifier.
        window_id: u64,
    },
    /// Move keyboard focus to a workspace item.
    FocusWorkspace {
        /// Target workspace identifier.
        workspace_id: u64,
    },
    /// Activate/select a workspace item.
    ActivateWorkspace {
        /// Target workspace identifier.
        workspace_id: u64,
    },
    /// Move keyboard focus to a tab within a workspace.
    FocusTab {
        /// Owning workspace identifier.
        workspace_id: u64,
        /// Target tab identifier.
        tab_id: u64,
    },
    /// Activate/select a tab within a workspace.
    ActivateTab {
        /// Owning workspace identifier.
        workspace_id: u64,
        /// Target tab identifier.
        tab_id: u64,
    },
    /// Focus a terminal pane within a workspace and tab.
    FocusPane {
        /// Owning workspace identifier.
        workspace_id: u64,
        /// Owning tab identifier.
        tab_id: u64,
        /// Target pane identifier.
        pane_id: u64,
    },
    /// Scroll a terminal pane into view.
    ScrollPaneIntoView {
        /// Owning workspace identifier.
        workspace_id: u64,
        /// Owning tab identifier.
        tab_id: u64,
        /// Target pane identifier.
        pane_id: u64,
    },
    /// Activate (click/toggle) an interactive sidebar control.
    ActivateControl {
        /// Target control identifier.
        control_id: u64,
    },
    /// Move keyboard focus to an interactive sidebar control.
    FocusControl {
        /// Target control identifier.
        control_id: u64,
    },
    /// Focus the command history palette search input.
    FocusHistorySearch,
    /// Update the command history palette search query text.
    SetHistoryQuery {
        /// Sanitized query text.
        query: String,
    },
    /// Activate/execute a command history palette entry.
    ActivateHistoryItem {
        /// Target history entry identifier.
        item_id: u64,
    },
    /// Move keyboard focus to a command history palette entry.
    FocusHistoryItem {
        /// Target history entry identifier.
        item_id: u64,
    },
}

/// Translate an `accesskit::ActionRequest` using the active `NodeId -> NodeTarget` map.
pub(crate) fn translate_action_request(
    targets: &BTreeMap<NodeId, NodeTarget>,
    request: &ActionRequest,
) -> Option<A11yActionEvent> {
    if request.target_tree != TreeId::ROOT {
        tracing::debug!(
            action = ?request.action,
            target_id = request.target_node.0,
            "ignoring accessibility action for non-root tree"
        );
        return None;
    }

    let target = *targets.get(&request.target_node)?;
    let event = match (target, request.action) {
        (NodeTarget::Window { window_id }, Action::Focus) => {
            Some(A11yActionEvent::FocusWindow { window_id })
        }
        (NodeTarget::Workspace { workspace_id }, Action::Focus) => {
            Some(A11yActionEvent::FocusWorkspace { workspace_id })
        }
        (NodeTarget::Workspace { workspace_id }, Action::Click) => {
            Some(A11yActionEvent::ActivateWorkspace { workspace_id })
        }
        (
            NodeTarget::Tab {
                workspace_id,
                tab_id,
            },
            Action::Focus,
        ) => Some(A11yActionEvent::FocusTab {
            workspace_id,
            tab_id,
        }),
        (
            NodeTarget::Tab {
                workspace_id,
                tab_id,
            },
            Action::Click,
        ) => Some(A11yActionEvent::ActivateTab {
            workspace_id,
            tab_id,
        }),
        (
            NodeTarget::Pane {
                workspace_id,
                tab_id,
                pane_id,
            },
            Action::Focus,
        ) => Some(A11yActionEvent::FocusPane {
            workspace_id,
            tab_id,
            pane_id,
        }),
        (
            NodeTarget::Pane {
                workspace_id,
                tab_id,
                pane_id,
            },
            Action::ScrollIntoView,
        ) => Some(A11yActionEvent::ScrollPaneIntoView {
            workspace_id,
            tab_id,
            pane_id,
        }),
        (
            NodeTarget::Control {
                control_id,
                is_disabled: false,
            },
            Action::Click,
        ) => Some(A11yActionEvent::ActivateControl { control_id }),
        (
            NodeTarget::Control {
                control_id,
                is_disabled: false,
            },
            Action::Focus,
        ) => Some(A11yActionEvent::FocusControl { control_id }),
        (NodeTarget::HistorySearch, Action::Focus) => {
            Some(A11yActionEvent::FocusHistorySearch)
        }
        (NodeTarget::HistorySearch, Action::SetValue) => match request.data.as_ref() {
            Some(ActionData::Value(raw)) => Some(A11yActionEvent::SetHistoryQuery {
                query: sanitize_label(raw),
            }),
            _ => None,
        },
        (NodeTarget::HistoryItem { item_id }, Action::Click) => {
            Some(A11yActionEvent::ActivateHistoryItem { item_id })
        }
        (NodeTarget::HistoryItem { item_id }, Action::Focus) => {
            Some(A11yActionEvent::FocusHistoryItem { item_id })
        }
        _ => None,
    };

    tracing::debug!(
        action = ?request.action,
        target_id = request.target_node.0,
        dispatched = event.is_some(),
        "processed accessibility action request"
    );
    event
}

/// Read-only provider of the current Ourio [`WindowState`] for lazy AT-SPI activation.
pub trait A11yStateProvider {
    /// Produce a fresh [`WindowState`] snapshot for the window.
    fn snapshot_state(&self) -> WindowState;
}

/// Sink receiving typed [`A11yActionEvent`] values dispatched from assistive technologies.
pub trait A11yActionSink {
    /// Handle a translated accessibility action event.
    fn handle_action(&mut self, event: A11yActionEvent);
}

/// Synchronous AT-SPI / AccessKit adapter bridge implementing `ActivationHandler`,
/// `ActionHandler`, and `DeactivationHandler`.
///
/// The live `accesskit_unix::Adapter` window hookup in `frontends/rioterm` plugs into this
/// bridge without requiring this crate to depend on an async runtime or windowing stack.
///
/// # Example
///
/// ```
/// use accesskit::{Action, ActionHandler, ActionRequest, ActivationHandler, TreeId};
/// use ourio_a11y_keymap::a11y::{
///     A11yActionEvent, A11yActionSink, A11yStateProvider, AtSpiAdapter, FocusTarget,
///     NodeKind, WindowState, node_id_for,
/// };
///
/// struct StaticProvider(WindowState);
/// impl A11yStateProvider for StaticProvider {
///     fn snapshot_state(&self) -> WindowState {
///         self.0.clone()
///     }
/// }
///
/// struct VecSink(Vec<A11yActionEvent>);
/// impl A11yActionSink for VecSink {
///     fn handle_action(&mut self, event: A11yActionEvent) {
///         self.0.push(event);
///     }
/// }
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
/// let mut adapter = AtSpiAdapter::new(StaticProvider(state), VecSink(Vec::new()));
/// assert!(adapter.request_initial_tree().is_some());
/// adapter.do_action(ActionRequest {
///     action: Action::Focus,
///     target_tree: TreeId::ROOT,
///     target_node: node_id_for(NodeKind::Window, 1),
///     data: None,
/// });
/// assert_eq!(
///     adapter.sink().0,
///     vec![A11yActionEvent::FocusWindow { window_id: 1 }]
/// );
/// ```
#[derive(Debug)]
pub struct AtSpiAdapter<P, S> {
    builder: A11yTreeBuilder,
    provider: P,
    sink: S,
    active: bool,
}

impl<P, S> AtSpiAdapter<P, S>
where
    P: A11yStateProvider,
    S: A11yActionSink,
{
    /// Create an inactive adapter bridge backed by `provider` and `sink`.
    #[must_use]
    pub fn new(provider: P, sink: S) -> Self {
        Self {
            builder: A11yTreeBuilder::new(),
            provider,
            sink,
            active: false,
        }
    }

    /// Return `true` when assistive technology has activated the tree.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Borrow the underlying state provider.
    #[must_use]
    pub const fn provider(&self) -> &P {
        &self.provider
    }

    /// Mutably borrow the underlying state provider.
    pub const fn provider_mut(&mut self) -> &mut P {
        &mut self.provider
    }

    /// Borrow the underlying action sink.
    #[must_use]
    pub const fn sink(&self) -> &S {
        &self.sink
    }

    /// Mutably borrow the underlying action sink.
    pub const fn sink_mut(&mut self) -> &mut S {
        &mut self.sink
    }

    /// Build an incremental [`TreeUpdate`] if the adapter is currently active.
    #[must_use]
    pub fn update_if_active(&mut self) -> Option<TreeUpdate> {
        if !self.active {
            return None;
        }
        let state = self.provider.snapshot_state();
        Some(self.builder.build_incremental_update(&state))
    }
}

impl<P, S> ActivationHandler for AtSpiAdapter<P, S>
where
    P: A11yStateProvider,
    S: A11yActionSink,
{
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.active = true;
        self.builder.reset();
        let state = self.provider.snapshot_state();
        let update = self.builder.build_incremental_update(&state);
        tracing::debug!(
            window_id = state.id,
            node_count = update.nodes.len(),
            "activated accessibility adapter with initial tree"
        );
        Some(update)
    }
}

impl<P, S> ActionHandler for AtSpiAdapter<P, S>
where
    P: A11yStateProvider,
    S: A11yActionSink,
{
    fn do_action(&mut self, request: ActionRequest) {
        if let Some(event) = self.builder.translate_action(&request) {
            self.sink.handle_action(event);
        }
    }
}

impl<P, S> DeactivationHandler for AtSpiAdapter<P, S>
where
    P: A11yStateProvider,
    S: A11yActionSink,
{
    fn deactivate_accessibility(&mut self) {
        self.active = false;
        self.builder.reset();
        tracing::debug!("deactivated accessibility adapter");
    }
}
