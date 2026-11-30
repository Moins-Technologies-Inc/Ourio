//! Wayland `org.kde.StatusNotifierItem` state model, transport trait, and tray controller.

use serde::{Deserialize, Serialize};
use tracing::{debug, info};

use crate::error::TrayError;
use crate::menu::{
    DbusMenuTree, InboxEntry, MenuCommand, MenuEventKind, MenuIdAllocator, SessionSummary,
    WorkspaceSummary,
};
use crate::notifications::{NotificationSource, NotificationUrgency};
use crate::sanitize::sanitize_title;
use crate::target::validate_identifier;

/// Standard D-Bus interface names, object paths, and item defaults for Wayland tray and
/// desktop notifications.
pub mod dbus_constants {
    /// `org.kde.StatusNotifierItem` interface name.
    pub const SNI_INTERFACE: &str = "org.kde.StatusNotifierItem";
    /// Standard SNI object path exported by Ourio.
    pub const SNI_OBJECT_PATH: &str = "/StatusNotifierItem";
    /// `org.kde.StatusNotifierWatcher` well-known bus name.
    pub const SNI_WATCHER_BUS_NAME: &str = "org.kde.StatusNotifierWatcher";
    /// `org.kde.StatusNotifierWatcher` object path.
    pub const SNI_WATCHER_OBJECT_PATH: &str = "/StatusNotifierWatcher";
    /// `com.canonical.dbusmenu` interface name.
    pub const DBUSMENU_INTERFACE: &str = "com.canonical.dbusmenu";
    /// Standard dbusmenu object path exported by Ourio.
    pub const DBUSMENU_OBJECT_PATH: &str = "/MenuBar";
    /// `org.freedesktop.Notifications` well-known bus name and interface.
    pub const NOTIFICATIONS_INTERFACE: &str = "org.freedesktop.Notifications";
    /// `org.freedesktop.Notifications` object path.
    pub const NOTIFICATIONS_OBJECT_PATH: &str = "/org/freedesktop/Notifications";
    /// Stable SNI `Id` property for Ourio.
    pub const SNI_ITEM_ID: &str = "tech.moins.ourio";
    /// Stable SNI `Category` property for Ourio.
    pub const SNI_CATEGORY: &str = "ApplicationStatus";
    /// Default desktop entry name for notification hints.
    pub const DESKTOP_ENTRY: &str = "tech.moins.ourio";
}

/// Maximum badge count rendered verbatim before capping to `"99+"`.
pub const MAX_BADGE_DISPLAY_COUNT: u32 = 99;

/// Default maximum number of unread inbox entries retained in [`TrayController`].
pub const DEFAULT_MAX_INBOX_ENTRIES: usize = 128;

pub(crate) fn format_badge_count(unread_count: u32) -> Option<String> {
    if unread_count == 0 {
        None
    } else if unread_count > MAX_BADGE_DISPLAY_COUNT {
        Some(format!("{MAX_BADGE_DISPLAY_COUNT}+"))
    } else {
        Some(unread_count.to_string())
    }
}

/// `org.kde.StatusNotifierItem.Status` property values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrayStatus {
    /// No unread notifications or active attention requests.
    Passive,
    /// Unread non-urgent notifications are present.
    Active,
    /// Urgent notification or Zellij attention request is active.
    NeedsAttention,
}

impl TrayStatus {
    /// Returns the canonical SNI `Status` string (`"Passive"`, `"Active"`, or
    /// `"NeedsAttention"`).
    #[must_use]
    pub const fn as_dbus_str(self) -> &'static str {
        match self {
            Self::Passive => "Passive",
            Self::Active => "Active",
            Self::NeedsAttention => "NeedsAttention",
        }
    }
}

/// Sanitized SNI `ToolTip` representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayTooltip {
    /// Optional icon name shown inside the tooltip.
    pub icon_name: String,
    /// Tooltip heading.
    pub title: String,
    /// Tooltip body summary.
    pub body: String,
}

/// Immutable snapshot of all `org.kde.StatusNotifierItem` properties exported by Ourio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusNotifierSnapshot {
    /// SNI `Category` (`"ApplicationStatus"`).
    pub category: String,
    /// SNI `Id` (`"tech.moins.ourio"`).
    pub id: String,
    /// SNI `Title` (`"Ourio"`).
    pub title: String,
    /// SNI `Status` (`Passive`, `Active`, or `NeedsAttention`).
    pub status: TrayStatus,
    /// Primary icon name (`IconName`).
    pub icon_name: String,
    /// Attention icon name (`AttentionIconName`).
    pub attention_icon_name: String,
    /// Overlay icon name reflecting badge state (`OverlayIconName`).
    pub overlay_icon_name: Option<String>,
    /// D-Bus object path to the `com.canonical.dbusmenu` tree (`Menu`).
    pub menu_path: String,
    /// Whether primary activation opens the menu (`ItemIsMenu`).
    pub item_is_menu: bool,
    /// Tooltip shown on tray hover (`ToolTip`).
    pub tooltip: TrayTooltip,
    /// Exact number of unread inbox entries.
    pub unread_count: u32,
    /// Exact number of entries/sessions requesting attention.
    pub attention_count: u32,
}

impl StatusNotifierSnapshot {
    /// Formats the live unread inbox count as a compact tray badge label (`"1"`..`"99"`,
    /// `"99+"`), or `None` when the inbox is empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::{SniTransport, StatusNotifierSnapshot, TrayController, TrayError};
    /// use ourio_tray::DbusMenuTree;
    ///
    /// struct NoopTransport;
    /// impl SniTransport for NoopTransport {
    ///     fn register_item(&mut self, _: &StatusNotifierSnapshot) -> Result<(), TrayError> { Ok(()) }
    ///     fn update_item(&mut self, _: &StatusNotifierSnapshot) -> Result<(), TrayError> { Ok(()) }
    ///     fn update_menu(&mut self, _: &DbusMenuTree) -> Result<(), TrayError> { Ok(()) }
    ///     fn unregister_item(&mut self) -> Result<(), TrayError> { Ok(()) }
    /// }
    ///
    /// let controller = TrayController::new(NoopTransport);
    /// assert_eq!(controller.snapshot().badge_label(), None);
    /// ```
    #[must_use]
    pub fn badge_label(&self) -> Option<String> {
        format_badge_count(self.unread_count)
    }
}

/// Transport abstraction for exporting `org.kde.StatusNotifierItem` and
/// `com.canonical.dbusmenu` over D-Bus (for example via `zbus`) or a test double.
pub trait SniTransport {
    /// Registers the StatusNotifierItem with `org.kde.StatusNotifierWatcher`.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if registration fails.
    fn register_item(&mut self, item: &StatusNotifierSnapshot) -> Result<(), TrayError>;

    /// Pushes updated SNI properties and signals (`NewStatus`, `NewIcon`, `NewToolTip`).
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if updating the item fails.
    fn update_item(&mut self, item: &StatusNotifierSnapshot) -> Result<(), TrayError>;

    /// Pushes an updated `com.canonical.dbusmenu` layout tree and emits `LayoutUpdated`.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if publishing the menu layout fails.
    fn update_menu(&mut self, menu: &DbusMenuTree) -> Result<(), TrayError>;

    /// Unregisters the StatusNotifierItem from the session bus.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if unregistration fails.
    fn unregister_item(&mut self) -> Result<(), TrayError>;
}

/// Synchronous controller coordinating SNI properties, live inbox badge state, and the
/// `com.canonical.dbusmenu` session/workspace menu.
pub struct TrayController<T: SniTransport> {
    transport: T,
    registered: bool,
    hide_when_idle: bool,
    max_inbox_entries: usize,
    inbox: Vec<InboxEntry>,
    sessions: Vec<SessionSummary>,
    workspaces: Vec<WorkspaceSummary>,
    menu_revision: u32,
    menu_ids: MenuIdAllocator,
    snapshot: StatusNotifierSnapshot,
    menu: DbusMenuTree,
}

impl<T: SniTransport> TrayController<T> {
    /// Creates a new unregistered [`TrayController`] with empty inbox, sessions, and
    /// workspaces, `hide_when_idle = false`, and [`DEFAULT_MAX_INBOX_ENTRIES`].
    #[must_use]
    pub fn new(transport: T) -> Self {
        Self::with_hide_when_idle(transport, false)
    }

    /// Creates a new unregistered [`TrayController`] with explicit `hide_when_idle`
    /// behavior (`false` keeps SNI `Status` as `Active` when idle so Waybar/KDE do not
    /// hide the tray icon).
    #[must_use]
    pub fn with_hide_when_idle(transport: T, hide_when_idle: bool) -> Self {
        let inbox = Vec::new();
        let sessions = Vec::new();
        let workspaces = Vec::new();
        let mut menu_ids = MenuIdAllocator::new();
        let snapshot = build_snapshot(&inbox, &sessions, hide_when_idle);
        let menu =
            DbusMenuTree::build_with_allocator(1, &inbox, &sessions, &workspaces, &mut menu_ids);
        Self {
            transport,
            registered: false,
            hide_when_idle,
            max_inbox_entries: DEFAULT_MAX_INBOX_ENTRIES,
            inbox,
            sessions,
            workspaces,
            menu_revision: 1,
            menu_ids,
            snapshot,
            menu,
        }
    }

    /// Sets the maximum number of inbox entries retained (clamped to at least `1`).
    #[must_use]
    pub fn with_max_inbox_entries(mut self, max_entries: usize) -> Self {
        self.max_inbox_entries = max_entries.max(1);
        self
    }

    /// Updates whether the tray reports `Passive` when idle (`0` unread and `0` attention).
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if pushing the updated SNI snapshot or menu fails.
    pub fn set_hide_when_idle(&mut self, hide_when_idle: bool) -> Result<(), TrayError> {
        if self.hide_when_idle == hide_when_idle {
            return Ok(());
        }
        self.apply_state(None, None, None, Some(hide_when_idle))
    }

    /// Registers the tray item and publishes its initial dbusmenu layout.
    ///
    /// If publishing the initial menu fails, `unregister_item` is called on a best-effort
    /// basis so the watcher does not retain a half-registered item.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if registration or initial menu publication fails.
    pub fn register(&mut self) -> Result<(), TrayError> {
        self.transport.register_item(&self.snapshot)?;
        if let Err(err) = self.transport.update_menu(&self.menu) {
            let _ = self.transport.unregister_item();
            return Err(err);
        }
        self.registered = true;
        info!(
            item_id = %self.snapshot.id,
            menu_revision = self.menu_revision,
            "registered Wayland StatusNotifierItem"
        );
        Ok(())
    }

    /// Unregisters the tray item if currently registered.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if unregistration fails.
    pub fn unregister(&mut self) -> Result<(), TrayError> {
        if self.registered {
            self.transport.unregister_item()?;
            self.registered = false;
            info!(item_id = %self.snapshot.id, "unregistered Wayland StatusNotifierItem");
        }
        Ok(())
    }

    /// Appends an unread inbox entry (replacing any existing entry with the same
    /// `entry_id`, evicting the oldest entry if full) and refreshes the SNI badge and
    /// dbusmenu tree.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if `entry.entry_id` is invalid, or
    /// [`TrayError::Transport`] if updating the tray host fails.
    pub fn push_inbox_entry(&mut self, mut entry: InboxEntry) -> Result<(), TrayError> {
        let _ = validate_identifier("inbox_entry", &entry.entry_id)?;
        entry.summary = sanitize_title(&entry.summary);

        let mut next_inbox = self.inbox.clone();
        next_inbox.retain(|existing| existing.entry_id != entry.entry_id);
        debug!(
            entry_id = %entry.entry_id,
            source = ?entry.source,
            urgency = ?entry.urgency,
            "adding tray inbox entry"
        );
        next_inbox.push(entry);
        while next_inbox.len() > self.max_inbox_entries {
            next_inbox.remove(0);
        }
        self.apply_state(Some(next_inbox), None, None, None)
    }

    /// Dismisses a single unread inbox entry by identifier, returning `true` if removed.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if `entry_id` is invalid, or
    /// [`TrayError::Transport`] if updating the tray host fails.
    pub fn dismiss_inbox_entry(&mut self, entry_id: &str) -> Result<bool, TrayError> {
        let _ = validate_identifier("inbox_entry", entry_id)?;
        let mut next_inbox = self.inbox.clone();
        let before = next_inbox.len();
        next_inbox.retain(|entry| entry.entry_id != entry_id);
        if next_inbox.len() == before {
            return Ok(false);
        }
        debug!(entry_id = %entry_id, "dismissed tray inbox entry");
        self.apply_state(Some(next_inbox), None, None, None)?;
        Ok(true)
    }

    /// Clears all unread inbox entries and resets the badge state.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::Transport`] if updating the tray host fails.
    pub fn clear_inbox(&mut self) -> Result<(), TrayError> {
        if self.inbox.is_empty() {
            return Ok(());
        }
        let cleared = self.inbox.len();
        debug!(cleared_count = cleared, "cleared tray inbox");
        self.apply_state(Some(Vec::new()), None, None, None)
    }

    /// Replaces the list of active sessions shown in the Sessions submenu.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if any `session_id` is invalid, or
    /// [`TrayError::Transport`] if updating the tray host fails.
    pub fn set_sessions(&mut self, sessions: Vec<SessionSummary>) -> Result<(), TrayError> {
        for session in &sessions {
            let _ = validate_identifier("session", &session.session_id)?;
        }
        self.apply_state(None, Some(sessions), None, None)
    }

    /// Replaces the list of workspaces shown in the Workspaces submenu.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if any `workspace_id` is invalid, or
    /// [`TrayError::Transport`] if updating the tray host fails.
    pub fn set_workspaces(&mut self, workspaces: Vec<WorkspaceSummary>) -> Result<(), TrayError> {
        for ws in &workspaces {
            let _ = validate_identifier("workspace", &ws.workspace_id)?;
        }
        self.apply_state(None, None, Some(workspaces), None)
    }

    /// Handles an incoming `com.canonical.dbusmenu.Event` and returns the resolved
    /// [`MenuCommand`], if any.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::UnknownMenuItem`] or [`TrayError::MenuItemNotActionable`] if
    /// `id` cannot be activated.
    pub fn handle_menu_event(
        &self,
        id: i32,
        event: MenuEventKind,
    ) -> Result<Option<MenuCommand>, TrayError> {
        let resolved = self.menu.resolve_event(id, event)?;
        debug!(menu_id = id, event = ?event, has_command = resolved.is_some(), "handled dbusmenu event");
        Ok(resolved)
    }

    /// Handles an incoming `org.kde.StatusNotifierItem.Activate(x, y)` primary click.
    #[must_use]
    pub const fn handle_activate(&self) -> MenuCommand {
        MenuCommand::OpenInbox
    }

    /// Returns the current SNI property snapshot.
    #[must_use]
    pub const fn snapshot(&self) -> &StatusNotifierSnapshot {
        &self.snapshot
    }

    /// Returns the current `com.canonical.dbusmenu` layout tree.
    #[must_use]
    pub const fn menu(&self) -> &DbusMenuTree {
        &self.menu
    }

    /// Returns a shared reference to the underlying transport.
    #[must_use]
    pub const fn transport(&self) -> &T {
        &self.transport
    }

    /// Returns a mutable reference to the underlying transport.
    #[must_use]
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    fn apply_state(
        &mut self,
        next_inbox: Option<Vec<InboxEntry>>,
        next_sessions: Option<Vec<SessionSummary>>,
        next_workspaces: Option<Vec<WorkspaceSummary>>,
        next_hide_when_idle: Option<bool>,
    ) -> Result<(), TrayError> {
        let inbox_ref = next_inbox.as_deref().unwrap_or(&self.inbox);
        let sessions_ref = next_sessions.as_deref().unwrap_or(&self.sessions);
        let workspaces_ref = next_workspaces.as_deref().unwrap_or(&self.workspaces);
        let hide_when_idle = next_hide_when_idle.unwrap_or(self.hide_when_idle);

        let next_revision = self.menu_revision.saturating_add(1);
        let mut next_menu_ids = self.menu_ids.clone();
        let next_snapshot = build_snapshot(inbox_ref, sessions_ref, hide_when_idle);
        let next_menu = DbusMenuTree::build_with_allocator(
            next_revision,
            inbox_ref,
            sessions_ref,
            workspaces_ref,
            &mut next_menu_ids,
        );

        if self.registered {
            self.transport.update_item(&next_snapshot)?;
            self.transport.update_menu(&next_menu)?;
        }

        if let Some(inbox) = next_inbox {
            self.inbox = inbox;
        }
        if let Some(sessions) = next_sessions {
            self.sessions = sessions;
        }
        if let Some(workspaces) = next_workspaces {
            self.workspaces = workspaces;
        }
        self.hide_when_idle = hide_when_idle;
        self.menu_revision = next_revision;
        self.menu_ids = next_menu_ids;
        self.snapshot = next_snapshot;
        self.menu = next_menu;
        Ok(())
    }
}

fn build_snapshot(
    inbox: &[InboxEntry],
    sessions: &[SessionSummary],
    hide_when_idle: bool,
) -> StatusNotifierSnapshot {
    let unread_count = u32::try_from(inbox.len()).unwrap_or(u32::MAX);
    let inbox_attention = inbox
        .iter()
        .filter(|entry| {
            entry.urgency == NotificationUrgency::Critical
                || entry.source == NotificationSource::Attention
        })
        .count();
    let session_attention = sessions.iter().filter(|s| s.needs_attention).count();
    let attention_count =
        u32::try_from(inbox_attention.saturating_add(session_attention)).unwrap_or(u32::MAX);

    let status = if attention_count > 0 {
        TrayStatus::NeedsAttention
    } else if unread_count > 0 || !hide_when_idle {
        TrayStatus::Active
    } else {
        TrayStatus::Passive
    };

    let overlay_icon_name = if attention_count > 0 {
        Some("ourio-badge-attention".to_owned())
    } else if unread_count > 0 {
        Some("ourio-badge-unread".to_owned())
    } else {
        None
    };

    let badge = format_badge_count(unread_count);
    let tooltip_body = match (badge.as_deref(), attention_count) {
        (None, 0) => "No unread notifications".to_owned(),
        (None, attn) => format!("{attn} session(s) need attention"),
        (Some(unread), 0) => format!("{unread} unread notification(s)"),
        (Some(unread), attn) => {
            format!("{unread} unread notification(s), {attn} needing attention")
        }
    };

    StatusNotifierSnapshot {
        category: dbus_constants::SNI_CATEGORY.to_owned(),
        id: dbus_constants::SNI_ITEM_ID.to_owned(),
        title: "Ourio".to_owned(),
        status,
        icon_name: "ourio-symbolic".to_owned(),
        attention_icon_name: "ourio-attention-symbolic".to_owned(),
        overlay_icon_name,
        menu_path: dbus_constants::DBUSMENU_OBJECT_PATH.to_owned(),
        item_is_menu: true,
        tooltip: TrayTooltip {
            icon_name: "ourio-symbolic".to_owned(),
            title: "Ourio".to_owned(),
            body: tooltip_body,
        },
        unread_count,
        attention_count,
    }
}
