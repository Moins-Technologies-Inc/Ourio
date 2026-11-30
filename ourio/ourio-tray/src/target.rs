//! Validated focus target identifiers for routing notification clicks to Ourio and Zellij.

use serde::{Deserialize, Serialize};

use crate::error::TrayError;

/// Maximum length in bytes of a target identifier.
pub const MAX_IDENTIFIER_LEN: usize = 128;

pub(crate) fn validate_identifier(kind: &'static str, raw: &str) -> Result<String, TrayError> {
    if raw.is_empty() {
        return Err(TrayError::InvalidIdentifier {
            kind,
            reason: "identifier must not be empty",
        });
    }
    if raw.len() > MAX_IDENTIFIER_LEN {
        return Err(TrayError::InvalidIdentifier {
            kind,
            reason: "identifier exceeds maximum length",
        });
    }
    if raw
        .chars()
        .any(|ch| ch.is_control() || crate::sanitize::is_disallowed_char(ch))
    {
        return Err(TrayError::InvalidIdentifier {
            kind,
            reason: "identifier contains control or disallowed characters",
        });
    }
    Ok(raw.to_owned())
}

/// Validated identifier of an Ourio Wayland window.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct WindowId(String);

impl WindowId {
    /// Validates and constructs a [`WindowId`].
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if `raw` is empty, exceeds
    /// [`MAX_IDENTIFIER_LEN`] bytes, or contains control, line-separator, or disallowed
    /// Unicode bidirectional/format characters.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::WindowId;
    ///
    /// let id = WindowId::new("win-1").expect("valid window id");
    /// assert_eq!(id.as_str(), "win-1");
    /// ```
    pub fn new(raw: impl AsRef<str>) -> Result<Self, TrayError> {
        validate_identifier("window", raw.as_ref()).map(Self)
    }

    /// Returns the underlying string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for WindowId {
    type Error = TrayError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Validated identifier of an Ourio workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct WorkspaceId(String);

impl WorkspaceId {
    /// Validates and constructs a [`WorkspaceId`].
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if `raw` is empty, exceeds
    /// [`MAX_IDENTIFIER_LEN`] bytes, or contains control, line-separator, or disallowed
    /// Unicode bidirectional/format characters.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::WorkspaceId;
    ///
    /// let id = WorkspaceId::new("ws-core").expect("valid workspace id");
    /// assert_eq!(id.as_str(), "ws-core");
    /// ```
    pub fn new(raw: impl AsRef<str>) -> Result<Self, TrayError> {
        validate_identifier("workspace", raw.as_ref()).map(Self)
    }

    /// Returns the underlying string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for WorkspaceId {
    type Error = TrayError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Validated identifier of an Ourio tab.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct TabId(String);

impl TabId {
    /// Validates and constructs a [`TabId`].
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if `raw` is empty, exceeds
    /// [`MAX_IDENTIFIER_LEN`] bytes, or contains control, line-separator, or disallowed
    /// Unicode bidirectional/format characters.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::TabId;
    ///
    /// let id = TabId::new("tab-2").expect("valid tab id");
    /// assert_eq!(id.as_str(), "tab-2");
    /// ```
    pub fn new(raw: impl AsRef<str>) -> Result<Self, TrayError> {
        validate_identifier("tab", raw.as_ref()).map(Self)
    }

    /// Returns the underlying string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for TabId {
    type Error = TrayError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Validated identifier of a Zellij pane inside an Ourio tab.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ZellijPaneId(String);

impl ZellijPaneId {
    /// Validates and constructs a [`ZellijPaneId`].
    ///
    /// # Errors
    ///
    /// Returns [`TrayError::InvalidIdentifier`] if `raw` is empty, exceeds
    /// [`MAX_IDENTIFIER_LEN`] bytes, or contains control, line-separator, or disallowed
    /// Unicode bidirectional/format characters.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::ZellijPaneId;
    ///
    /// let id = ZellijPaneId::new("pane-42").expect("valid pane id");
    /// assert_eq!(id.as_str(), "pane-42");
    /// ```
    pub fn new(raw: impl AsRef<str>) -> Result<Self, TrayError> {
        validate_identifier("zellij_pane", raw.as_ref()).map(Self)
    }

    /// Returns the underlying string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ZellijPaneId {
    type Error = TrayError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Full routing address of an Ourio window, workspace, tab, and optional Zellij pane.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FocusTarget {
    window_id: WindowId,
    workspace_id: WorkspaceId,
    tab_id: TabId,
    pane_id: Option<ZellijPaneId>,
}

impl FocusTarget {
    /// Constructs a [`FocusTarget`] from validated identifiers.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_tray::{FocusTarget, TabId, WindowId, WorkspaceId, ZellijPaneId};
    ///
    /// let target = FocusTarget::new(
    ///     WindowId::new("win-1").unwrap(),
    ///     WorkspaceId::new("ws-1").unwrap(),
    ///     TabId::new("tab-1").unwrap(),
    ///     Some(ZellijPaneId::new("pane-1").unwrap()),
    /// );
    /// assert_eq!(target.pane_id().map(ZellijPaneId::as_str), Some("pane-1"));
    /// ```
    #[must_use]
    pub fn new(
        window_id: WindowId,
        workspace_id: WorkspaceId,
        tab_id: TabId,
        pane_id: Option<ZellijPaneId>,
    ) -> Self {
        Self {
            window_id,
            workspace_id,
            tab_id,
            pane_id,
        }
    }

    /// Returns the originating Ourio window ID.
    #[must_use]
    pub fn window_id(&self) -> &WindowId {
        &self.window_id
    }

    /// Returns the originating Ourio workspace ID.
    #[must_use]
    pub fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace_id
    }

    /// Returns the originating Ourio tab ID.
    #[must_use]
    pub fn tab_id(&self) -> &TabId {
        &self.tab_id
    }

    /// Returns the originating Zellij pane ID, if the tab hosts a Zellij pane.
    #[must_use]
    pub fn pane_id(&self) -> Option<&ZellijPaneId> {
        self.pane_id.as_ref()
    }
}
