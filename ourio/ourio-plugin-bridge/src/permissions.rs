//! Exhaustive model of Zellij's 17 `PermissionType` variants and host-authoritative
//! permission sets.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// All 17 upstream Zellij (`v0.46.1`) plugin permission variants.
///
/// Every native Ourio UI capability maps strictly to one or more of these
/// variants so plugins can never escalate beyond Zellij's sandbox model.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum PermissionType {
    /// Read pane, tab, and session metadata.
    ReadApplicationState,
    /// Mutate layout, focus, tabs, or workspace state.
    ChangeApplicationState,
    /// Open files within the session workspace.
    OpenFiles,
    /// Execute commands inside panes or workspace tasks.
    RunCommands,
    /// Launch new terminal panes or Zellij plugins.
    OpenTerminalsOrPlugins,
    /// Write bytes directly to a pane's stdin stream.
    WriteToStdin,
    /// Perform outbound HTTP/HTTPS network requests.
    WebAccess,
    /// Read incoming `zellij pipe` CLI messages.
    ReadCliPipes,
    /// Send messages to or launch other Zellij plugins.
    MessageAndLaunchOtherPlugins,
    /// Modify runtime configuration or themes.
    Reconfigure,
    /// Access paths across the full host filesystem outside the workspace.
    FullHdAccess,
    /// Expose or bind a local web server/panel.
    StartWebServer,
    /// Intercept terminal keyboard or mouse input.
    InterceptInput,
    /// Read visible or scrollback pane text contents.
    ReadPaneContents,
    /// Execute elevated user actions on behalf of the user.
    RunActionsAsUser,
    /// Write text to the system clipboard.
    WriteToClipboard,
    /// Read environment variables from the active session.
    ReadSessionEnvironmentVariables,
}

impl PermissionType {
    /// All 17 upstream Zellij `PermissionType` variants in canonical order.
    pub const ALL: [Self; 17] = [
        Self::ReadApplicationState,
        Self::ChangeApplicationState,
        Self::OpenFiles,
        Self::RunCommands,
        Self::OpenTerminalsOrPlugins,
        Self::WriteToStdin,
        Self::WebAccess,
        Self::ReadCliPipes,
        Self::MessageAndLaunchOtherPlugins,
        Self::Reconfigure,
        Self::FullHdAccess,
        Self::StartWebServer,
        Self::InterceptInput,
        Self::ReadPaneContents,
        Self::RunActionsAsUser,
        Self::WriteToClipboard,
        Self::ReadSessionEnvironmentVariables,
    ];

    /// Returns the exact upstream Zellij variant name.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_plugin_bridge::PermissionType;
    ///
    /// assert_eq!(PermissionType::WriteToClipboard.as_str(), "WriteToClipboard");
    /// ```
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::ReadApplicationState => "ReadApplicationState",
            Self::ChangeApplicationState => "ChangeApplicationState",
            Self::OpenFiles => "OpenFiles",
            Self::RunCommands => "RunCommands",
            Self::OpenTerminalsOrPlugins => "OpenTerminalsOrPlugins",
            Self::WriteToStdin => "WriteToStdin",
            Self::WebAccess => "WebAccess",
            Self::ReadCliPipes => "ReadCliPipes",
            Self::MessageAndLaunchOtherPlugins => "MessageAndLaunchOtherPlugins",
            Self::Reconfigure => "Reconfigure",
            Self::FullHdAccess => "FullHdAccess",
            Self::StartWebServer => "StartWebServer",
            Self::InterceptInput => "InterceptInput",
            Self::ReadPaneContents => "ReadPaneContents",
            Self::RunActionsAsUser => "RunActionsAsUser",
            Self::WriteToClipboard => "WriteToClipboard",
            Self::ReadSessionEnvironmentVariables => "ReadSessionEnvironmentVariables",
        }
    }

    #[must_use]
    const fn bit(self) -> u32 {
        1_u32 << (self as u32)
    }
}

/// Bitmask-backed set of host-granted Zellij [`PermissionType`] capabilities.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::{PermissionSet, PermissionType};
///
/// let granted = PermissionSet::from_iter([PermissionType::ReadApplicationState]);
/// assert!(granted.contains(PermissionType::ReadApplicationState));
/// assert!(!granted.contains(PermissionType::FullHdAccess));
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PermissionSet {
    bits: u32,
}

impl PermissionSet {
    const ALL_MASK: u32 = (1_u32 << 17) - 1;

    /// Creates an empty permission set (zero capabilities).
    #[must_use]
    pub const fn empty() -> Self {
        Self { bits: 0 }
    }

    /// Creates a permission set containing all 17 Zellij permissions.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            bits: Self::ALL_MASK,
        }
    }

    /// Inserts a permission into the set.
    pub const fn insert(&mut self, permission: PermissionType) {
        self.bits |= permission.bit();
    }

    /// Removes a permission from the set.
    pub const fn remove(&mut self, permission: PermissionType) {
        self.bits &= !permission.bit();
    }

    /// Returns a new set with `permission` removed.
    #[must_use]
    pub const fn without(self, permission: PermissionType) -> Self {
        Self {
            bits: self.bits & !permission.bit(),
        }
    }

    /// Returns `true` if `permission` is present in this set.
    #[must_use]
    pub const fn contains(self, permission: PermissionType) -> bool {
        (self.bits & permission.bit()) != 0
    }

    /// Returns the number of granted permissions in this set.
    #[must_use]
    pub const fn len(self) -> usize {
        self.bits.count_ones() as usize
    }

    /// Returns `true` if no permissions are granted.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.bits == 0
    }

    /// Iterates over granted permissions in canonical [`PermissionType::ALL`] order.
    pub fn iter(self) -> impl Iterator<Item = PermissionType> {
        PermissionType::ALL
            .into_iter()
            .filter(move |perm| self.contains(*perm))
    }

    /// Returns all permissions from `required` that are missing from `self`,
    /// preserving the order of `required`.
    #[must_use]
    pub fn missing_from(self, required: &[PermissionType]) -> Vec<PermissionType> {
        required
            .iter()
            .copied()
            .filter(|perm| !self.contains(*perm))
            .collect()
    }
}

impl FromIterator<PermissionType> for PermissionSet {
    fn from_iter<T: IntoIterator<Item = PermissionType>>(iter: T) -> Self {
        let mut set = Self::empty();
        for perm in iter {
            set.insert(perm);
        }
        set
    }
}

/// Host-authoritative table mapping known Zellij plugin IDs to their granted
/// [`PermissionSet`].
///
/// Unregistered plugins are rejected fail-closed rather than granted defaults.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::{HostPermissionTable, PermissionSet, PermissionType};
///
/// let mut table = HostPermissionTable::new();
/// table.set_permissions(
///     "plugin.status",
///     PermissionSet::from_iter([PermissionType::ReadApplicationState]),
/// );
/// assert!(table.get("plugin.status").is_some());
/// assert!(table.get("plugin.unknown").is_none());
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HostPermissionTable {
    entries: BTreeMap<String, PermissionSet>,
}

impl HostPermissionTable {
    /// Creates an empty host permission table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets or replaces the host-authoritative permissions for `plugin_id`.
    pub fn set_permissions(
        &mut self,
        plugin_id: impl Into<String>,
        permissions: PermissionSet,
    ) {
        self.entries.insert(plugin_id.into(), permissions);
    }

    /// Removes `plugin_id` from the table, returning its previous permissions if any.
    pub fn revoke_plugin(&mut self, plugin_id: &str) -> Option<PermissionSet> {
        self.entries.remove(plugin_id)
    }

    /// Looks up the host-authoritative permissions for `plugin_id`.
    #[must_use]
    pub fn get(&self, plugin_id: &str) -> Option<PermissionSet> {
        self.entries.get(plugin_id).copied()
    }
}
