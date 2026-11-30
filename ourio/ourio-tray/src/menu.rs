//! `com.canonical.dbusmenu` tree model and action dispatch for the Ourio Wayland tray.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::error::TrayError;
use crate::notifications::{NotificationSource, NotificationUrgency};
use crate::sanitize::{MAX_LABEL_CHARS, escape_dbusmenu_label, sanitize_label, sanitize_title};
use crate::sni::format_badge_count;
use crate::target::FocusTarget;

/// Maximum number of recent inbox entries rendered directly inside the tray submenu.
pub const MAX_MENU_INBOX_ITEMS: usize = 8;

/// Static dbusmenu item ID for the root container node.
pub const ROOT_MENU_ID: i32 = 0;

/// Static dbusmenu item ID for the Inbox quick action.
pub const MENU_ID_INBOX: i32 = 1;

/// Static dbusmenu item ID for the Recent Inbox submenu container.
pub const MENU_ID_INBOX_RECENT: i32 = 2;

/// Static dbusmenu item ID for the Sessions submenu container.
pub const MENU_ID_SESSIONS: i32 = 3;

/// Static dbusmenu item ID for the Workspaces submenu container.
pub const MENU_ID_WORKSPACES: i32 = 4;

/// Static dbusmenu item ID for the New Window quick action.
pub const MENU_ID_NEW_WINDOW: i32 = 5;

/// Static dbusmenu item ID for the Clear Inbox quick action.
pub const MENU_ID_CLEAR_INBOX: i32 = 6;

const FIRST_DYNAMIC_ID: i32 = 100;

/// `com.canonical.dbusmenu` item type property (`"standard"` or `"separator"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuItemType {
    /// Regular clickable item or submenu parent.
    Standard,
    /// Visual separator line.
    Separator,
}

impl MenuItemType {
    /// Returns the canonical `com.canonical.dbusmenu` `type` property string.
    #[must_use]
    pub const fn as_dbus_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Separator => "separator",
        }
    }
}

/// Incoming `com.canonical.dbusmenu.Event` kind from the tray host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuEventKind {
    /// User activated the menu item.
    Clicked,
    /// User hovered over the menu item.
    Hovered,
    /// Submenu was opened.
    Opened,
    /// Submenu was closed.
    Closed,
}

/// Summary of an active Ourio/Zellij session shown in the tray menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    /// Stable session identifier.
    pub session_id: String,
    /// Display name (sanitized when rendered into the menu).
    pub name: String,
    /// Number of panes currently open in this session.
    pub pane_count: u32,
    /// Whether the session currently requests user attention.
    pub needs_attention: bool,
}

impl SessionSummary {
    /// Creates a new [`SessionSummary`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::SessionSummary;
    ///
    /// let s = SessionSummary::new("dev-main", "dev-main", 4, false);
    /// assert_eq!(s.pane_count, 4);
    /// ```
    #[must_use]
    pub fn new(
        session_id: impl Into<String>,
        name: impl Into<String>,
        pane_count: u32,
        needs_attention: bool,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            name: name.into(),
            pane_count,
            needs_attention,
        }
    }
}

/// Summary of an Ourio workspace shown in the tray menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSummary {
    /// Stable workspace identifier.
    pub workspace_id: String,
    /// Display name (sanitized when rendered into the menu).
    pub name: String,
    /// Whether this workspace is currently active.
    pub active: bool,
}

impl WorkspaceSummary {
    /// Creates a new [`WorkspaceSummary`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::WorkspaceSummary;
    ///
    /// let ws = WorkspaceSummary::new("ws-core", "Core", true);
    /// assert!(ws.active);
    /// ```
    #[must_use]
    pub fn new(workspace_id: impl Into<String>, name: impl Into<String>, active: bool) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            name: name.into(),
            active,
        }
    }
}

/// Unread OSC 7501 or attention notification entry tracked in the tray inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxEntry {
    /// Stable inbox entry identifier.
    pub entry_id: String,
    /// Summary title (sanitized when rendered into the menu).
    pub summary: String,
    /// Origin of the notification.
    pub source: NotificationSource,
    /// Urgency level of the notification.
    pub urgency: NotificationUrgency,
    /// Originating window/workspace/tab/Zellij pane target.
    pub target: FocusTarget,
}

impl InboxEntry {
    /// Creates a new [`InboxEntry`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::{
    ///     FocusTarget, InboxEntry, NotificationSource, NotificationUrgency, TabId, WindowId,
    ///     WorkspaceId,
    /// };
    ///
    /// let target = FocusTarget::new(
    ///     WindowId::new("w1").unwrap(),
    ///     WorkspaceId::new("ws1").unwrap(),
    ///     TabId::new("t1").unwrap(),
    ///     None,
    /// );
    /// let entry = InboxEntry::new(
    ///     "e1",
    ///     "Build complete",
    ///     NotificationSource::Osc7501,
    ///     NotificationUrgency::Normal,
    ///     target,
    /// );
    /// assert_eq!(entry.entry_id, "e1");
    /// ```
    #[must_use]
    pub fn new(
        entry_id: impl Into<String>,
        summary: impl Into<String>,
        source: NotificationSource,
        urgency: NotificationUrgency,
        target: FocusTarget,
    ) -> Self {
        let raw_summary = summary.into();
        Self {
            entry_id: entry_id.into(),
            summary: sanitize_title(&raw_summary),
            source,
            urgency,
            target,
        }
    }
}

/// Typed command emitted when a user clicks an actionable dbusmenu item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuCommand {
    /// Open the Ourio notification inbox drawer/view.
    OpenInbox,
    /// Focus the originating target of a specific inbox entry.
    FocusInboxEntry {
        /// Clicked inbox entry identifier.
        entry_id: String,
        /// Originating focus target.
        target: FocusTarget,
    },
    /// Clear all unread inbox entries.
    ClearInbox,
    /// Switch to or focus the selected session.
    FocusSession {
        /// Selected session identifier.
        session_id: String,
    },
    /// Switch to the selected workspace.
    SwitchWorkspace {
        /// Selected workspace identifier.
        workspace_id: String,
    },
    /// Spawn a new Ourio terminal window.
    NewWindow,
}

/// Single node in a `com.canonical.dbusmenu` layout tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuNode {
    /// Unique node identifier within the menu tree.
    pub id: i32,
    /// Canonical item type (`standard` or `separator`).
    pub item_type: MenuItemType,
    /// Sanitized display label (empty for root and separators).
    pub label: String,
    /// Whether the item can be activated.
    pub enabled: bool,
    /// Whether the item is visible.
    pub visible: bool,
    /// Optional icon name for the item.
    pub icon_name: Option<String>,
    /// Child menu nodes (non-empty for root and submenus).
    pub children: Vec<MenuNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum DynamicItemKey {
    InboxEntry(String),
    Session(String),
    Workspace(String),
    EmptyInboxPlaceholder,
    EmptySessionsPlaceholder,
    EmptyWorkspacesPlaceholder,
    Separator(u8),
}

#[derive(Debug, Clone)]
pub(crate) struct MenuIdAllocator {
    next_id: i32,
    active_ids: HashMap<DynamicItemKey, i32>,
}

impl MenuIdAllocator {
    pub(crate) fn new() -> Self {
        Self {
            next_id: FIRST_DYNAMIC_ID,
            active_ids: HashMap::new(),
        }
    }

    fn alloc(
        &mut self,
        key: DynamicItemKey,
        next_active: &mut HashMap<DynamicItemKey, i32>,
    ) -> i32 {
        if let Some(&existing) = self.active_ids.get(&key)
            && !next_active.values().any(|&used| used == existing)
        {
            next_active.insert(key, existing);
            return existing;
        }

        loop {
            let candidate = self.next_id;
            self.next_id = if self.next_id == i32::MAX {
                FIRST_DYNAMIC_ID
            } else {
                self.next_id + 1
            };
            let in_prev = self.active_ids.values().any(|&used| used == candidate);
            let in_next = next_active.values().any(|&used| used == candidate);
            if !in_prev && !in_next {
                next_active.insert(key, candidate);
                return candidate;
            }
        }
    }
}

/// Complete `com.canonical.dbusmenu` layout snapshot with revision and action lookup table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbusMenuTree {
    revision: u32,
    root: MenuNode,
    actions: HashMap<i32, MenuCommand>,
    node_state: HashMap<i32, (MenuItemType, bool, bool)>,
}

impl DbusMenuTree {
    /// Builds a fresh `com.canonical.dbusmenu` layout tree for the given revision and state.
    #[must_use]
    pub fn build(
        revision: u32,
        inbox: &[InboxEntry],
        sessions: &[SessionSummary],
        workspaces: &[WorkspaceSummary],
    ) -> Self {
        let mut allocator = MenuIdAllocator::new();
        Self::build_with_allocator(revision, inbox, sessions, workspaces, &mut allocator)
    }

    pub(crate) fn build_with_allocator(
        revision: u32,
        inbox: &[InboxEntry],
        sessions: &[SessionSummary],
        workspaces: &[WorkspaceSummary],
        allocator: &mut MenuIdAllocator,
    ) -> Self {
        let mut next_active = HashMap::new();
        let mut actions = HashMap::new();

        let unread = inbox.len();
        let unread_u32 = u32::try_from(unread).unwrap_or(u32::MAX);
        let inbox_label = match format_badge_count(unread_u32) {
            None => "Inbox".to_owned(),
            Some(badge) => format!("Inbox ({badge})"),
        };
        actions.insert(MENU_ID_INBOX, MenuCommand::OpenInbox);
        actions.insert(MENU_ID_NEW_WINDOW, MenuCommand::NewWindow);
        if unread > 0 {
            actions.insert(MENU_ID_CLEAR_INBOX, MenuCommand::ClearInbox);
        }

        let recent_children: Vec<MenuNode> = if inbox.is_empty() {
            let id = allocator.alloc(DynamicItemKey::EmptyInboxPlaceholder, &mut next_active);
            vec![MenuNode {
                id,
                item_type: MenuItemType::Standard,
                label: "No unread notifications".to_owned(),
                enabled: false,
                visible: true,
                icon_name: None,
                children: Vec::new(),
            }]
        } else {
            inbox
                .iter()
                .rev()
                .take(MAX_MENU_INBOX_ITEMS)
                .map(|entry| {
                    let id = allocator.alloc(
                        DynamicItemKey::InboxEntry(entry.entry_id.clone()),
                        &mut next_active,
                    );
                    let prefix = if entry.urgency == NotificationUrgency::Critical
                        || entry.source == NotificationSource::Attention
                    {
                        "! "
                    } else {
                        ""
                    };
                    let raw = format!("{prefix}{}", entry.summary);
                    let label = escape_dbusmenu_label(&sanitize_label(&raw, MAX_LABEL_CHARS));
                    actions.insert(
                        id,
                        MenuCommand::FocusInboxEntry {
                            entry_id: entry.entry_id.clone(),
                            target: entry.target.clone(),
                        },
                    );
                    MenuNode {
                        id,
                        item_type: MenuItemType::Standard,
                        label,
                        enabled: true,
                        visible: true,
                        icon_name: None,
                        children: Vec::new(),
                    }
                })
                .collect()
        };

        let session_children: Vec<MenuNode> = if sessions.is_empty() {
            let id = allocator.alloc(DynamicItemKey::EmptySessionsPlaceholder, &mut next_active);
            vec![MenuNode {
                id,
                item_type: MenuItemType::Standard,
                label: "No active sessions".to_owned(),
                enabled: false,
                visible: true,
                icon_name: None,
                children: Vec::new(),
            }]
        } else {
            sessions
                .iter()
                .map(|session| {
                    let id = allocator.alloc(
                        DynamicItemKey::Session(session.session_id.clone()),
                        &mut next_active,
                    );
                    let marker = if session.needs_attention { "! " } else { "" };
                    let raw = format!("{marker}{} ({} panes)", session.name, session.pane_count);
                    let label = escape_dbusmenu_label(&sanitize_label(&raw, MAX_LABEL_CHARS));
                    actions.insert(
                        id,
                        MenuCommand::FocusSession {
                            session_id: session.session_id.clone(),
                        },
                    );
                    MenuNode {
                        id,
                        item_type: MenuItemType::Standard,
                        label,
                        enabled: true,
                        visible: true,
                        icon_name: None,
                        children: Vec::new(),
                    }
                })
                .collect()
        };

        let workspace_children: Vec<MenuNode> = if workspaces.is_empty() {
            let id = allocator.alloc(DynamicItemKey::EmptyWorkspacesPlaceholder, &mut next_active);
            vec![MenuNode {
                id,
                item_type: MenuItemType::Standard,
                label: "No workspaces".to_owned(),
                enabled: false,
                visible: true,
                icon_name: None,
                children: Vec::new(),
            }]
        } else {
            workspaces
                .iter()
                .map(|ws| {
                    let id = allocator.alloc(
                        DynamicItemKey::Workspace(ws.workspace_id.clone()),
                        &mut next_active,
                    );
                    let marker = if ws.active { "* " } else { "" };
                    let raw = format!("{marker}{}", ws.name);
                    let label = escape_dbusmenu_label(&sanitize_label(&raw, MAX_LABEL_CHARS));
                    actions.insert(
                        id,
                        MenuCommand::SwitchWorkspace {
                            workspace_id: ws.workspace_id.clone(),
                        },
                    );
                    MenuNode {
                        id,
                        item_type: MenuItemType::Standard,
                        label,
                        enabled: true,
                        visible: true,
                        icon_name: None,
                        children: Vec::new(),
                    }
                })
                .collect()
        };

        let sep1 = allocator.alloc(DynamicItemKey::Separator(1), &mut next_active);
        let sep2 = allocator.alloc(DynamicItemKey::Separator(2), &mut next_active);
        allocator.active_ids = next_active;

        let root = MenuNode {
            id: ROOT_MENU_ID,
            item_type: MenuItemType::Standard,
            label: String::new(),
            enabled: true,
            visible: true,
            icon_name: None,
            children: vec![
                MenuNode {
                    id: MENU_ID_INBOX,
                    item_type: MenuItemType::Standard,
                    label: inbox_label,
                    enabled: true,
                    visible: true,
                    icon_name: Some("mail-unread-symbolic".to_owned()),
                    children: Vec::new(),
                },
                MenuNode {
                    id: MENU_ID_INBOX_RECENT,
                    item_type: MenuItemType::Standard,
                    label: "Recent Notifications".to_owned(),
                    enabled: true,
                    visible: true,
                    icon_name: None,
                    children: recent_children,
                },
                MenuNode {
                    id: MENU_ID_CLEAR_INBOX,
                    item_type: MenuItemType::Standard,
                    label: "Mark All Read".to_owned(),
                    enabled: unread > 0,
                    visible: true,
                    icon_name: None,
                    children: Vec::new(),
                },
                MenuNode {
                    id: sep1,
                    item_type: MenuItemType::Separator,
                    label: String::new(),
                    enabled: false,
                    visible: true,
                    icon_name: None,
                    children: Vec::new(),
                },
                MenuNode {
                    id: MENU_ID_SESSIONS,
                    item_type: MenuItemType::Standard,
                    label: format!("Sessions ({})", sessions.len()),
                    enabled: true,
                    visible: true,
                    icon_name: Some("utilities-terminal-symbolic".to_owned()),
                    children: session_children,
                },
                MenuNode {
                    id: MENU_ID_WORKSPACES,
                    item_type: MenuItemType::Standard,
                    label: format!("Workspaces ({})", workspaces.len()),
                    enabled: true,
                    visible: true,
                    icon_name: Some("view-grid-symbolic".to_owned()),
                    children: workspace_children,
                },
                MenuNode {
                    id: sep2,
                    item_type: MenuItemType::Separator,
                    label: String::new(),
                    enabled: false,
                    visible: true,
                    icon_name: None,
                    children: Vec::new(),
                },
                MenuNode {
                    id: MENU_ID_NEW_WINDOW,
                    item_type: MenuItemType::Standard,
                    label: "New Window".to_owned(),
                    enabled: true,
                    visible: true,
                    icon_name: Some("window-new-symbolic".to_owned()),
                    children: Vec::new(),
                },
            ],
        };

        let mut node_state = HashMap::new();
        index_nodes(&root, &mut node_state);

        Self {
            revision,
            root,
            actions,
            node_state,
        }
    }

    /// Returns the monotonic `com.canonical.dbusmenu` revision number.
    #[must_use]
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// Returns the root menu node (`id == 0`).
    #[must_use]
    pub const fn root(&self) -> &MenuNode {
        &self.root
    }

    /// Returns a depth-first flattened view of all nodes in the menu tree.
    #[must_use]
    pub fn flatten(&self) -> Vec<&MenuNode> {
        let mut out = Vec::new();
        collect_nodes(&self.root, &mut out);
        out
    }

    /// Resolves a dbusmenu event into an optional [`MenuCommand`].
    ///
    /// Returns `Ok(None)` for non-activation events (`Hovered`, `Opened`, `Closed`) on
    /// valid nodes, `Ok(Some(cmd))` when an actionable item is clicked, or a typed
    /// [`TrayError`] if the ID is unknown, disabled, a separator, or a container.
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::UnknownMenuItem`] if `id` is not present in this layout tree,
    /// or [`TrayError::MenuItemNotActionable`] if `id` is a separator, root/submenu
    /// container, disabled item, or has no bound command.
    pub fn resolve_event(
        &self,
        id: i32,
        event: MenuEventKind,
    ) -> Result<Option<MenuCommand>, TrayError> {
        let Some(&(item_type, enabled, has_children)) = self.node_state.get(&id) else {
            return Err(TrayError::UnknownMenuItem { id });
        };

        if event != MenuEventKind::Clicked {
            return Ok(None);
        }

        if item_type == MenuItemType::Separator {
            return Err(TrayError::MenuItemNotActionable {
                id,
                reason: "separator item cannot be clicked",
            });
        }
        if id == ROOT_MENU_ID || has_children {
            return Err(TrayError::MenuItemNotActionable {
                id,
                reason: "submenu container has no direct click action",
            });
        }
        if !enabled {
            return Err(TrayError::MenuItemNotActionable {
                id,
                reason: "menu item is disabled",
            });
        }

        let Some(cmd) = self.actions.get(&id) else {
            return Err(TrayError::MenuItemNotActionable {
                id,
                reason: "menu item has no bound command",
            });
        };
        Ok(Some(cmd.clone()))
    }
}

fn index_nodes(node: &MenuNode, map: &mut HashMap<i32, (MenuItemType, bool, bool)>) {
    map.insert(
        node.id,
        (node.item_type, node.enabled, !node.children.is_empty()),
    );
    for child in &node.children {
        index_nodes(child, map);
    }
}

fn collect_nodes<'a>(node: &'a MenuNode, out: &mut Vec<&'a MenuNode>) {
    out.push(node);
    for child in &node.children {
        collect_nodes(child, out);
    }
}
