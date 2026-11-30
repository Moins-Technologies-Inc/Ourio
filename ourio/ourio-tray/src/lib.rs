//! Wayland StatusNotifierItem tray, `com.canonical.dbusmenu` session/workspace menu, and
//! interactive `org.freedesktop.Notifications` action dispatcher for Ourio.
//!
//! This crate provides a synchronous, transport-agnostic core that models:
//! - `org.kde.StatusNotifierItem` state, live OSC 7501/notification inbox badge counts,
//!   and Zellij attention status (`AttentionTrayIcon` concept).
//! - `com.canonical.dbusmenu` layout trees with Inbox, Sessions, Workspaces, and New
//!   Window quick actions plus validated menu event dispatch.
//! - `org.freedesktop.Notifications` payload sanitization (stripping ANSI/OSC escapes,
//!   control characters, and Unicode bidi/format chars with UTF-8 char-boundary
//!   truncation) and click-to-focus routing with stale-target detection.
//!
//! # Transport boundary
//!
//! This crate intentionally stays synchronous with zero async runtime so it compiles fast
//! and can be tested deterministically in isolation. [`SniTransport`] and
//! [`NotificationTransport`] define the synchronous wire boundary; the live async `zbus`
//! D-Bus adapter binds in `frontends/rioterm` where Rio's workspace `zbus` dependency lives.
//!
//! # Examples
//!
//! ```
//! use ourio_tray::{FocusTarget, TabId, WindowId, WorkspaceId, ZellijPaneId, sanitize_title};
//!
//! let target = FocusTarget::new(
//!     WindowId::new("win-1").unwrap(),
//!     WorkspaceId::new("ws-core").unwrap(),
//!     TabId::new("tab-1").unwrap(),
//!     Some(ZellijPaneId::new("pane-3").unwrap()),
//! );
//! assert_eq!(target.window_id().as_str(), "win-1");
//! assert_eq!(sanitize_title("\x1b[31mBuild done\x1b[0m"), "Build done");
//! ```

pub mod error;
pub mod menu;
pub mod notifications;
pub mod sanitize;
pub mod sni;
pub mod target;

pub use crate::error::{StaleTargetReason, TargetLevel, TrayError};
pub use crate::menu::{
    DbusMenuTree, InboxEntry, MAX_MENU_INBOX_ITEMS, MENU_ID_CLEAR_INBOX, MENU_ID_INBOX,
    MENU_ID_INBOX_RECENT, MENU_ID_NEW_WINDOW, MENU_ID_SESSIONS, MENU_ID_WORKSPACES, MenuCommand,
    MenuEventKind, MenuItemType, MenuNode, ROOT_MENU_ID, SessionSummary, WorkspaceSummary,
};
pub use crate::notifications::{
    ACTION_KEY_DEFAULT, ACTION_KEY_DISMISS, ActionOutcome, CloseReason,
    DEFAULT_MAX_ACTIVE_NOTIFICATIONS, DbusNotificationPayload, FocusRouter, NotificationDispatcher,
    NotificationHints, NotificationRequest, NotificationSource, NotificationTransport,
    NotificationUrgency,
};
pub use crate::sanitize::{
    MAX_BODY_CHARS, MAX_LABEL_CHARS, MAX_TITLE_CHARS, escape_dbusmenu_label,
    escape_notification_markup, sanitize_body, sanitize_label, sanitize_title, truncate_chars,
};
pub use crate::sni::{
    DEFAULT_MAX_INBOX_ENTRIES, MAX_BADGE_DISPLAY_COUNT, SniTransport, StatusNotifierSnapshot,
    TrayController, TrayStatus, TrayTooltip, dbus_constants,
};
pub use crate::target::{
    FocusTarget, MAX_IDENTIFIER_LEN, TabId, WindowId, WorkspaceId, ZellijPaneId,
};
