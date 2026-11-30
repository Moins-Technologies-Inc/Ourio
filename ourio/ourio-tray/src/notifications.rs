//! Interactive `org.freedesktop.Notifications` payload model and click-to-focus dispatcher.

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::error::{StaleTargetReason, TrayError};
use crate::sanitize::{
    MAX_LABEL_CHARS, escape_notification_markup, sanitize_body, sanitize_label, sanitize_title,
};
use crate::sni::dbus_constants;
use crate::target::FocusTarget;

/// Default maximum number of active OS notifications tracked simultaneously.
pub const DEFAULT_MAX_ACTIVE_NOTIFICATIONS: usize = 64;

/// Default D-Bus action key invoked when the user clicks the notification body.
pub const ACTION_KEY_DEFAULT: &str = "default";

/// Action key for explicitly dismissing a notification.
pub const ACTION_KEY_DISMISS: &str = "dismiss";

/// Source that originated a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NotificationSource {
    /// Terminal OSC 7501 notification escape sequence.
    Osc7501,
    /// Zellij attention / waiting-for-input event.
    Attention,
    /// Internal Ourio system notification.
    System,
}

/// `org.freedesktop.Notifications` urgency hint (`0 = Low`, `1 = Normal`, `2 = Critical`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum NotificationUrgency {
    /// Low urgency (`0`).
    Low = 0,
    /// Normal urgency (`1`).
    Normal = 1,
    /// Critical urgency (`2`).
    Critical = 2,
}

impl NotificationUrgency {
    /// Returns the numeric byte value defined by the Desktop Notifications Specification.
    #[must_use]
    pub const fn as_dbus_byte(self) -> u8 {
        self as u8
    }
}

/// Reason code delivered by `org.freedesktop.Notifications.NotificationClosed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CloseReason {
    /// The notification expired (`1`).
    Expired,
    /// The notification was dismissed by the user (`2`).
    DismissedByUser,
    /// The notification was closed by a `CloseNotification` call (`3`).
    ClosedByCall,
    /// Undefined/reserved reason (`4` or unknown).
    Undefined,
}

impl CloseReason {
    /// Converts a raw D-Bus `NotificationClosed` reason code into [`CloseReason`].
    #[must_use]
    pub const fn from_dbus_code(code: u32) -> Self {
        match code {
            1 => Self::Expired,
            2 => Self::DismissedByUser,
            3 => Self::ClosedByCall,
            _ => Self::Undefined,
        }
    }
}

/// Caller-supplied notification request prior to sanitization and dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRequest {
    /// Origin of the notification.
    pub source: NotificationSource,
    /// Unsanitized summary/title.
    pub summary: String,
    /// Unsanitized body text.
    pub body: String,
    /// Urgency level.
    pub urgency: NotificationUrgency,
    /// Timeout in milliseconds (`-1` = server default, `0` = never expire).
    pub expire_timeout_ms: i32,
    /// Optional freedesktop notification category (for example `"im.received"`).
    pub category: Option<String>,
    /// Originating Ourio window, workspace, tab, and optional Zellij pane.
    pub target: FocusTarget,
    /// Optional existing notification ID to replace (`0` creates a new notification).
    pub replaces_id: u32,
}

impl NotificationRequest {
    /// Creates a new [`NotificationRequest`] with normal urgency and server-default timeout.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::{
    ///     FocusTarget, NotificationRequest, NotificationSource, TabId, WindowId, WorkspaceId,
    /// };
    ///
    /// let target = FocusTarget::new(
    ///     WindowId::new("win-1").unwrap(),
    ///     WorkspaceId::new("ws-1").unwrap(),
    ///     TabId::new("tab-1").unwrap(),
    ///     None,
    /// );
    /// let req = NotificationRequest::new(
    ///     NotificationSource::Osc7501,
    ///     "Tests passed",
    ///     "42 passed, 0 failed",
    ///     target,
    /// );
    /// assert_eq!(req.expire_timeout_ms, -1);
    /// ```
    #[must_use]
    pub fn new(
        source: NotificationSource,
        summary: impl Into<String>,
        body: impl Into<String>,
        target: FocusTarget,
    ) -> Self {
        Self {
            source,
            summary: summary.into(),
            body: body.into(),
            urgency: NotificationUrgency::Normal,
            expire_timeout_ms: -1,
            category: None,
            target,
            replaces_id: 0,
        }
    }

    /// Sets the urgency level on this request.
    #[must_use]
    pub const fn with_urgency(mut self, urgency: NotificationUrgency) -> Self {
        self.urgency = urgency;
        self
    }

    /// Sets the expiration timeout in milliseconds (`-1` for daemon default).
    #[must_use]
    pub const fn with_expire_timeout_ms(mut self, timeout_ms: i32) -> Self {
        self.expire_timeout_ms = timeout_ms;
        self
    }

    /// Sets an existing notification ID to replace.
    #[must_use]
    pub const fn with_replaces_id(mut self, replaces_id: u32) -> Self {
        self.replaces_id = replaces_id;
        self
    }

    /// Sets an optional freedesktop notification category.
    #[must_use]
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }
}

/// Structured `org.freedesktop.Notifications` hints dictionary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationHints {
    /// Urgency hint (`urgency`).
    pub urgency: NotificationUrgency,
    /// Desktop entry hint (`desktop-entry`).
    pub desktop_entry: String,
    /// Optional category hint (`category`).
    pub category: Option<String>,
    /// Whether the notification should bypass persistence (`transient`).
    pub transient: bool,
}

/// Sanitized payload ready for `org.freedesktop.Notifications.Notify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbusNotificationPayload {
    /// Application name (`"Ourio"`).
    pub app_name: String,
    /// Notification ID to replace, or `0` for a new notification.
    pub replaces_id: u32,
    /// Icon name (`"ourio"`).
    pub app_icon: String,
    /// Sanitized and truncated summary.
    pub summary: String,
    /// Sanitized and truncated body.
    pub body: String,
    /// Alternating `[action_key, label, ...]` pairs per the freedesktop spec.
    pub actions: Vec<String>,
    /// Hints dictionary.
    pub hints: NotificationHints,
    /// Timeout in milliseconds (`-1` = server default).
    pub expire_timeout_ms: i32,
}

/// Outcome of handling an `org.freedesktop.Notifications.ActionInvoked` signal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionOutcome {
    /// The originating Ourio window/workspace/tab/Zellij pane was validated and focused.
    Focused(FocusTarget),
    /// The notification was explicitly dismissed and closed.
    Dismissed {
        /// Closed notification ID.
        notification_id: u32,
    },
}

/// Transport abstraction for `org.freedesktop.Notifications` (implemented via `zbus` or a
/// mock in tests).
pub trait NotificationTransport {
    /// Sends `org.freedesktop.Notifications.Notify` and returns the daemon-assigned ID.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if the D-Bus call fails.
    fn notify(&mut self, payload: &DbusNotificationPayload) -> Result<u32, TrayError>;

    /// Sends `org.freedesktop.Notifications.CloseNotification` for `id`.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if the D-Bus call fails.
    fn close_notification(&mut self, id: u32) -> Result<(), TrayError>;
}

/// Router that validates and focuses the originating Ourio window, workspace, tab, and
/// Zellij pane when a notification action is clicked.
pub trait FocusRouter {
    /// Verifies that every level of `target` still exists.
    ///
    /// # Errors
    ///
    /// Returns [`StaleTargetReason`] naming the highest hierarchy level that no longer exists.
    fn validate_target(&self, target: &FocusTarget) -> Result<(), StaleTargetReason>;

    /// Focuses the validated target.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError`] if the window manager or Zellij IPC rejects the focus request.
    fn focus(&mut self, target: &FocusTarget) -> Result<(), TrayError>;
}

#[derive(Debug, Clone)]
struct TrackedNotification {
    source: NotificationSource,
    target: FocusTarget,
}

/// Synchronous dispatcher tracking active OS notifications and routing clicks back to the
/// originating Ourio window, workspace, tab, and Zellij pane.
pub struct NotificationDispatcher<N: NotificationTransport, F: FocusRouter> {
    transport: N,
    focus_router: F,
    max_active: usize,
    escape_markup: bool,
    active: HashMap<u32, TrackedNotification>,
    order: VecDeque<u32>,
}

impl<N: NotificationTransport, F: FocusRouter> NotificationDispatcher<N, F> {
    /// Creates a new [`NotificationDispatcher`] with [`DEFAULT_MAX_ACTIVE_NOTIFICATIONS`]
    /// and `body-markup` XML escaping enabled by default.
    #[must_use]
    pub fn new(transport: N, focus_router: F) -> Self {
        Self::with_capacity(transport, focus_router, DEFAULT_MAX_ACTIVE_NOTIFICATIONS)
    }

    /// Creates a new [`NotificationDispatcher`] with a custom bounded tracking capacity
    /// (clamped to at least `1`) and `body-markup` XML escaping enabled by default.
    #[must_use]
    pub fn with_capacity(transport: N, focus_router: F, max_active: usize) -> Self {
        Self {
            transport,
            focus_router,
            max_active: max_active.max(1),
            escape_markup: true,
            active: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// Configures whether notification bodies XML-escape `&`, `<`, and `>` (enabled by
    /// default for daemons advertising `body-markup`).
    #[must_use]
    pub const fn with_escape_markup(mut self, escape_markup: bool) -> Self {
        self.escape_markup = escape_markup;
        self
    }

    /// Updates whether notification bodies XML-escape `&`, `<`, and `>`.
    pub const fn set_escape_markup(&mut self, escape_markup: bool) {
        self.escape_markup = escape_markup;
    }

    /// Sanitizes and dispatches a notification, returning the daemon-assigned ID.
    ///
    /// Notification body text is never logged.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if the daemon call fails, if the daemon returns
    /// invalid notification ID `0`, or if evicting the oldest notification fails.
    pub fn send(&mut self, request: NotificationRequest) -> Result<u32, TrayError> {
        let summary = sanitize_title(&request.summary);
        let raw_body = sanitize_body(&request.body);
        let body = if self.escape_markup {
            escape_notification_markup(&raw_body)
        } else {
            raw_body
        };
        let category = request
            .category
            .as_deref()
            .map(|cat| sanitize_label(cat, MAX_LABEL_CHARS))
            .filter(|cat| !cat.is_empty());

        let payload = DbusNotificationPayload {
            app_name: "Ourio".to_owned(),
            replaces_id: request.replaces_id,
            app_icon: "ourio".to_owned(),
            summary,
            body,
            actions: vec![
                ACTION_KEY_DEFAULT.to_owned(),
                "Focus".to_owned(),
                ACTION_KEY_DISMISS.to_owned(),
                "Dismiss".to_owned(),
            ],
            hints: NotificationHints {
                urgency: request.urgency,
                desktop_entry: dbus_constants::DESKTOP_ENTRY.to_owned(),
                category,
                transient: false,
            },
            expire_timeout_ms: request.expire_timeout_ms,
        };

        let id = self.transport.notify(&payload)?;
        if id == 0 {
            return Err(TrayError::Transport {
                operation: "notify".to_owned(),
                detail: "notification daemon returned invalid id 0".to_owned(),
            });
        }

        info!(
            notification_id = id,
            source = ?request.source,
            urgency = ?request.urgency,
            summary_chars = payload.summary.chars().count(),
            body_chars = payload.body.chars().count(),
            window_id = %request.target.window_id().as_str(),
            workspace_id = %request.target.workspace_id().as_str(),
            tab_id = %request.target.tab_id().as_str(),
            "dispatched OS notification"
        );

        let is_replacement = self.active.contains_key(&id);
        if is_replacement {
            self.order.retain(|existing| *existing != id);
        }

        // Track the live notification before attempting eviction so a failed eviction
        // close never orphans the newly created daemon notification.
        self.active.insert(
            id,
            TrackedNotification {
                source: request.source,
                target: request.target,
            },
        );
        self.order.push_back(id);

        if !is_replacement {
            self.evict_if_full()?;
        }
        Ok(id)
    }

    /// Handles an `org.freedesktop.Notifications.ActionInvoked(id, action_key)` signal.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::UnknownNotification`] if `notification_id` is not tracked,
    /// [`TrayError::UnknownAction`] if `action_key` is unrecognized,
    /// [`TrayError::StaleTarget`] if the originating target no longer exists, or
    /// [`TrayError::Transport`] if focusing or closing the notification fails.
    pub fn handle_action_invoked(
        &mut self,
        notification_id: u32,
        action_key: &str,
    ) -> Result<ActionOutcome, TrayError> {
        let Some((source, target)) = self
            .active
            .get(&notification_id)
            .map(|tracked| (tracked.source, tracked.target.clone()))
        else {
            return Err(TrayError::UnknownNotification {
                id: notification_id,
            });
        };

        match action_key {
            ACTION_KEY_DEFAULT => {
                if let Err(stale) = self.focus_router.validate_target(&target) {
                    warn!(
                        notification_id,
                        source = ?source,
                        stale_level = ?stale.level,
                        stale_id = %stale.id,
                        "notification focus target is stale"
                    );
                    let _ = self.transport.close_notification(notification_id);
                    let _ = self.remove_tracked(notification_id);
                    return Err(stale.into());
                }
                self.focus_router.focus(&target)?;
                let _ = self.remove_tracked(notification_id);
                debug!(
                    notification_id,
                    window_id = %target.window_id().as_str(),
                    workspace_id = %target.workspace_id().as_str(),
                    tab_id = %target.tab_id().as_str(),
                    "focused notification target"
                );
                Ok(ActionOutcome::Focused(target))
            }
            ACTION_KEY_DISMISS => {
                self.transport.close_notification(notification_id)?;
                let _ = self.remove_tracked(notification_id);
                debug!(notification_id, "dismissed notification via action");
                Ok(ActionOutcome::Dismissed { notification_id })
            }
            other => Err(TrayError::UnknownAction {
                notification_id,
                action_key: other.to_owned(),
            }),
        }
    }

    /// Handles an `org.freedesktop.Notifications.NotificationClosed(id, reason)` signal.
    pub fn handle_notification_closed(
        &mut self,
        notification_id: u32,
        reason: CloseReason,
    ) -> Option<FocusTarget> {
        let removed = self.remove_tracked(notification_id);
        if removed.is_some() {
            debug!(notification_id, reason = ?reason, "removed closed notification");
        }
        removed.map(|entry| entry.target)
    }

    /// Closes all active notifications associated with `target` (for example when the user
    /// manually focuses that pane), returning the number of notifications closed.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if closing any matching notification fails; unclosed
    /// notifications remain tracked.
    pub fn close_for_target(&mut self, target: &FocusTarget) -> Result<usize, TrayError> {
        let matching_ids: Vec<u32> = self
            .order
            .iter()
            .copied()
            .filter(|id| {
                self.active
                    .get(id)
                    .is_some_and(|entry| &entry.target == target)
            })
            .collect();

        for id in &matching_ids {
            self.transport.close_notification(*id)?;
            let _ = self.remove_tracked(*id);
        }
        Ok(matching_ids.len())
    }

    /// Returns the number of currently tracked active notifications.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// Returns a shared reference to the notification transport.
    #[must_use]
    pub const fn transport(&self) -> &N {
        &self.transport
    }

    /// Returns a mutable reference to the notification transport.
    #[must_use]
    pub fn transport_mut(&mut self) -> &mut N {
        &mut self.transport
    }

    /// Returns a shared reference to the focus router.
    #[must_use]
    pub const fn focus_router(&self) -> &F {
        &self.focus_router
    }

    /// Returns a mutable reference to the focus router.
    #[must_use]
    pub fn focus_router_mut(&mut self) -> &mut F {
        &mut self.focus_router
    }

    fn evict_if_full(&mut self) -> Result<(), TrayError> {
        while self.active.len() > self.max_active {
            let Some(&oldest_id) = self.order.front() else {
                break;
            };
            if !self.active.contains_key(&oldest_id) {
                let _ = self.order.pop_front();
                continue;
            }
            debug!(
                evicted_id = oldest_id,
                max_active = self.max_active,
                "evicting oldest active notification"
            );
            self.transport.close_notification(oldest_id)?;
            let _ = self.order.pop_front();
            let _ = self.active.remove(&oldest_id);
        }
        Ok(())
    }

    fn remove_tracked(&mut self, id: u32) -> Option<TrackedNotification> {
        self.order.retain(|existing| *existing != id);
        self.active.remove(&id)
    }
}
