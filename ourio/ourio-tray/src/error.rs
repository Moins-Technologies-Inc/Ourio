//! Typed error definitions for `ourio-tray`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Hierarchy level of a [`FocusTarget`](crate::FocusTarget) that failed validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TargetLevel {
    /// Top-level Ourio Wayland window.
    Window,
    /// Workspace inside an Ourio window.
    Workspace,
    /// Tab inside an Ourio workspace.
    Tab,
    /// Zellij pane inside an Ourio tab.
    ZellijPane,
}

/// Reason a notification focus target could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaleTargetReason {
    /// Hierarchy level where the target was no longer found.
    pub level: TargetLevel,
    /// Identifier that was missing or closed.
    pub id: String,
}

impl StaleTargetReason {
    /// Creates a new stale-target reason for the given hierarchy level and identifier.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::{StaleTargetReason, TargetLevel};
    ///
    /// let reason = StaleTargetReason::new(TargetLevel::ZellijPane, "pane-7");
    /// assert_eq!(reason.level, TargetLevel::ZellijPane);
    /// assert_eq!(reason.id, "pane-7");
    /// ```
    #[must_use]
    pub fn new(level: TargetLevel, id: impl Into<String>) -> Self {
        Self {
            level,
            id: id.into(),
        }
    }
}

/// Errors returned by tray, dbusmenu, and notification operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TrayError {
    /// An identifier (window, workspace, tab, pane, or action key) failed validation.
    #[error("invalid {kind} identifier: {reason}")]
    InvalidIdentifier {
        /// Kind of identifier (for example `"window"` or `"zellij_pane"`).
        kind: &'static str,
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// A D-Bus or transport backend operation failed.
    #[error("tray transport error during {operation}: {detail}")]
    Transport {
        /// Transport operation that failed.
        operation: String,
        /// Sanitized transport error detail.
        detail: String,
    },

    /// A dbusmenu event referenced an unknown menu item identifier.
    #[error("unknown dbusmenu item id {id}")]
    UnknownMenuItem {
        /// Menu item identifier received from the tray host.
        id: i32,
    },

    /// A dbusmenu event targeted a separator, root node, or disabled item.
    #[error("dbusmenu item {id} is not actionable: {reason}")]
    MenuItemNotActionable {
        /// Menu item identifier received from the tray host.
        id: i32,
        /// Reason the item cannot be activated.
        reason: &'static str,
    },

    /// A notification action signal referenced an unknown or already-closed notification ID.
    #[error("unknown or already-closed notification id {id}")]
    UnknownNotification {
        /// Notification ID received from `ActionInvoked`.
        id: u32,
    },

    /// A notification action signal referenced an action key not registered for that notification.
    #[error("unknown action key '{action_key}' for notification {notification_id}")]
    UnknownAction {
        /// Notification ID received from `ActionInvoked`.
        notification_id: u32,
        /// Action key received from `ActionInvoked`.
        action_key: String,
    },

    /// The originating window, workspace, tab, or Zellij pane no longer exists.
    #[error("stale focus target at {level:?} ('{id}')")]
    StaleTarget {
        /// Hierarchy level where resolution failed.
        level: TargetLevel,
        /// Missing identifier at that level.
        id: String,
    },
}

impl From<StaleTargetReason> for TrayError {
    fn from(reason: StaleTargetReason) -> Self {
        Self::StaleTarget {
            level: reason.level,
            id: reason.id,
        }
    }
}
