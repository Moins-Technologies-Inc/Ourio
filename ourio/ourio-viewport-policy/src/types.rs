//! Domain types for multi-client viewport non-clamping, auto-parking, and
//! claim-viewport policy decisions (`OUR-M2-3` / `OD-2`).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ViewportPolicyError;

/// Maximum UTF-8 byte length permitted for a [`ClientId`].
pub const MAX_CLIENT_ID_LEN: usize = 128;

/// Default maximum number of concurrently tracked clients in a controller.
pub const DEFAULT_MAX_CLIENTS: usize = 256;

/// Upper bound permitted for [`ViewportPolicyConfig::max_clients`].
pub const MAX_CLIENTS_LIMIT: usize = 4_096;

/// Default maximum number of retained audit events in the controller's ring buffer.
pub const DEFAULT_MAX_AUDIT_EVENTS: usize = 1024;

/// Upper bound permitted for [`ViewportPolicyConfig::max_audit_events`].
pub const MAX_AUDIT_EVENTS_LIMIT: usize = 65_536;

/// Validated, bounded identifier for an attached Ourio client window.
///
/// Identifiers must be `1..=128` ASCII bytes, start with an ASCII alphanumeric
/// character or `_`, and contain only ASCII alphanumeric characters, `-`, `_`,
/// or `.`.
///
/// # Examples
///
/// ```
/// use ourio_viewport_policy::ClientId;
///
/// let id = ClientId::new("window-1")?;
/// assert_eq!(id.as_str(), "window-1");
/// assert!(ClientId::new("-invalid").is_err());
/// # Ok::<(), ourio_viewport_policy::ViewportPolicyError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ClientId(String);

impl ClientId {
    /// Validates and constructs a new [`ClientId`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_viewport_policy::ClientId;
    ///
    /// let id = ClientId::new("ourio_main.1")?;
    /// assert_eq!(id.as_str(), "ourio_main.1");
    /// # Ok::<(), ourio_viewport_policy::ViewportPolicyError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::InvalidClientId`] if `raw` is empty,
    /// overlong, starts with `-`, is `.`/`..`, or contains disallowed characters.
    pub fn new(raw: impl AsRef<str>) -> Result<Self, ViewportPolicyError> {
        let s = raw.as_ref();
        let bytes = s.as_bytes();
        let Some(&first) = bytes.first() else {
            return Err(ViewportPolicyError::InvalidClientId {
                reason: "client id must not be empty",
            });
        };
        if bytes.len() > MAX_CLIENT_ID_LEN {
            return Err(ViewportPolicyError::InvalidClientId {
                reason: "client id must be at most 128 bytes",
            });
        }
        if s == "." || s == ".." {
            return Err(ViewportPolicyError::InvalidClientId {
                reason: "client id must not be '.' or '..'",
            });
        }
        if first == b'-' {
            return Err(ViewportPolicyError::InvalidClientId {
                reason: "client id must not start with '-'",
            });
        }
        if !(first.is_ascii_alphanumeric() || first == b'_')
            || !bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(ViewportPolicyError::InvalidClientId {
                reason: "client id contains disallowed characters",
            });
        }
        Ok(Self(s.to_owned()))
    }

    /// Returns the validated client identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for ClientId {
    type Error = ViewportPolicyError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ClientId> for String {
    fn from(value: ClientId) -> Self {
        value.0
    }
}

/// Terminal viewport dimensions in character cells (`cols x rows`).
///
/// # Examples
///
/// ```
/// use ourio_viewport_policy::CellSize;
///
/// let a = CellSize::new(160, 48)?;
/// let b = CellSize::new(80, 60)?;
/// assert_eq!(a.min_dims(b), CellSize::new(80, 48)?);
/// # Ok::<(), ourio_viewport_policy::ViewportPolicyError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawCellSize")]
pub struct CellSize {
    /// Viewport width in character columns (must be `> 0`).
    pub cols: u16,
    /// Viewport height in character rows (must be `> 0`).
    pub rows: u16,
}

#[derive(Deserialize)]
struct RawCellSize {
    cols: u16,
    rows: u16,
}

impl TryFrom<RawCellSize> for CellSize {
    type Error = ViewportPolicyError;

    fn try_from(raw: RawCellSize) -> Result<Self, Self::Error> {
        Self::new(raw.cols, raw.rows)
    }
}

impl CellSize {
    /// Constructs a validated non-zero [`CellSize`].
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::InvalidCellSize`] if `cols == 0` or `rows == 0`.
    pub const fn new(cols: u16, rows: u16) -> Result<Self, ViewportPolicyError> {
        if cols == 0 || rows == 0 {
            return Err(ViewportPolicyError::InvalidCellSize { cols, rows });
        }
        Ok(Self { cols, rows })
    }

    /// Returns the component-wise minimum of `self` and `other`, matching stock
    /// Zellij's same-tab multi-client `min(cols, rows)` sizing rule.
    #[must_use]
    pub const fn min_dims(self, other: Self) -> Self {
        Self {
            cols: if self.cols < other.cols {
                self.cols
            } else {
                other.cols
            },
            rows: if self.rows < other.rows {
                self.rows
            } else {
                other.rows
            },
        }
    }

    /// Returns `true` when `effective` is strictly smaller than `self` in
    /// columns, rows, or both.
    #[must_use]
    pub const fn is_clamped_by(self, effective: Self) -> bool {
        effective.cols < self.cols || effective.rows < self.rows
    }
}

/// Visibility state of an Ourio window attached to a Zellij session.
///
/// # Examples
///
/// ```
/// use ourio_viewport_policy::WindowVisibility;
///
/// assert!(WindowVisibility::VisibleFocused.is_visible());
/// assert!(WindowVisibility::Minimized.requires_parking());
/// assert!(WindowVisibility::OffScreenWorkspace.requires_parking());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowVisibility {
    /// Window is visible on screen and currently focused.
    VisibleFocused,
    /// Window is visible on screen but not focused.
    VisibleUnfocused,
    /// Window is minimized / iconified.
    Minimized,
    /// Window is hidden (for example withdrawn to tray or unmapped).
    Hidden,
    /// Window resides on a non-active compositor workspace / off-screen output.
    OffScreenWorkspace,
}

impl WindowVisibility {
    /// Returns `true` if the window is visible to the user (`VisibleFocused` or
    /// `VisibleUnfocused`).
    #[must_use]
    pub const fn is_visible(self) -> bool {
        matches!(self, Self::VisibleFocused | Self::VisibleUnfocused)
    }

    /// Returns `true` if the window must be auto-parked so it cannot clamp
    /// active Zellij tabs (`Minimized`, `Hidden`, or `OffScreenWorkspace`).
    #[must_use]
    pub const fn requires_parking(self) -> bool {
        !self.is_visible()
    }
}

/// Reason a client was parked by the viewport policy engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParkReason {
    /// Auto-parked due to a non-visible window state.
    Visibility(WindowVisibility),
    /// Parked because another visible client on the same tab invoked `claim_viewport`.
    ClaimedByPeer {
        /// Identifier of the client that claimed the tab viewport.
        claimer_id: ClientId,
    },
}

/// Current parking state of a tracked client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParkingState {
    /// Client is active and contributes its viewport size to its active tab.
    Active,
    /// Client was auto-parked due to non-visible window state.
    AutoParked {
        /// Non-visible window state that triggered auto-parking.
        visibility: WindowVisibility,
    },
    /// Client was parked when a same-tab peer invoked `claim_viewport`.
    ClaimParked {
        /// Identifier of the client that claimed the viewport.
        claimed_by: ClientId,
    },
}

impl ParkingState {
    /// Returns `true` if the client is currently parked (either auto-parked or
    /// claim-parked).
    #[must_use]
    pub const fn is_parked(&self) -> bool {
        !matches!(self, Self::Active)
    }
}

/// Parameters for attaching a new Ourio client to [`crate::ViewportPolicyController`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientAttachment {
    /// Validated unique identifier for the Ourio client window.
    pub client_id: ClientId,
    /// Target Zellij session name (validated via `ourio-zellij-bridge`).
    pub session_name: String,
    /// Stable Zellij tab identifier currently viewed by the client.
    pub active_tab_id: u32,
    /// Requested viewport dimensions in cells.
    pub size: CellSize,
    /// Initial window visibility state.
    pub visibility: WindowVisibility,
}

/// Immutable snapshot of a tracked client's state inside the controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSnapshot {
    /// Unique client identifier.
    pub client_id: ClientId,
    /// Validated Zellij session name.
    pub session_name: String,
    /// Active Zellij tab identifier.
    pub active_tab_id: u32,
    /// Requested viewport dimensions in cells.
    pub size: CellSize,
    /// Current window visibility state.
    pub visibility: WindowVisibility,
    /// Current parking state.
    pub parking: ParkingState,
}

/// Action descriptor embedded in [`ClampIndicator`] allowing the UI to invoke
/// `claim_viewport` for a clamped same-tab client (`OD-2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimViewportAction {
    /// Clamped client that would claim the tab viewport.
    pub client_id: ClientId,
    /// Zellij session name containing the clamped tab.
    pub session_name: String,
    /// Zellij tab identifier being claimed.
    pub tab_id: u32,
    /// Competing active same-tab clients that would be parked.
    pub peers_to_park: Vec<ClientId>,
}

/// Typed indicator surfaced when two or more visible clients share the same
/// Zellij tab and a smaller client shrinks a larger client's effective viewport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClampIndicator {
    /// Shared Zellij tab identifier.
    pub tab_id: u32,
    /// Effective `min(cols, rows)` dimensions across active clients on the tab.
    pub effective_size: CellSize,
    /// Larger dimensions requested by this client.
    pub requested_size: CellSize,
    /// Sorted list of active same-tab peers whose smaller dimensions clamp this client.
    pub clamping_client_ids: Vec<ClientId>,
    /// Typed action payload to claim full viewport size on this tab.
    pub claim_action: ClaimViewportAction,
}

/// Side-effect action emitted by [`crate::ViewportPolicyController`] for the
/// Ourio Zellij bridge runtime to execute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ViewportAction {
    /// Detach/park the client's viewport contribution so it cannot clamp active tabs.
    ParkClient {
        /// Identifier of the client to park.
        client_id: ClientId,
        /// Zellij session name from which the client is parked.
        session_name: String,
    },
    /// Restore a previously parked client back to its active tab.
    RestoreClient {
        /// Identifier of the client to restore.
        client_id: ClientId,
        /// Zellij session name to re-attach.
        session_name: String,
        /// Tab identifier to focus upon restore.
        tab_id: u32,
    },
}

/// Structured audit event recorded for every deterministic policy transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PolicyAuditEvent {
    /// A client attached to the policy controller.
    ClientAttached {
        /// Attached client identifier.
        client_id: ClientId,
        /// Validated session name.
        session_name: String,
        /// Initial tab identifier.
        tab_id: u32,
        /// Requested cell dimensions.
        size: CellSize,
        /// Initial visibility state.
        visibility: WindowVisibility,
    },
    /// A client detached from the policy controller.
    ClientDetached {
        /// Detached client identifier.
        client_id: ClientId,
        /// Session name the client belonged to.
        session_name: String,
        /// Last active tab identifier.
        tab_id: u32,
    },
    /// A client was parked (either auto-parked or claim-parked).
    ClientParked {
        /// Parked client identifier.
        client_id: ClientId,
        /// Session name.
        session_name: String,
        /// Reason the client was parked.
        reason: ParkReason,
    },
    /// A previously parked client was restored to active participation.
    ClientRestored {
        /// Restored client identifier.
        client_id: ClientId,
        /// Session name.
        session_name: String,
        /// Active tab identifier upon restore.
        tab_id: u32,
    },
    /// A visible client claimed full viewport dimensions on a shared tab.
    ViewportClaimed {
        /// Claiming client identifier.
        claimer_id: ClientId,
        /// Session name.
        session_name: String,
        /// Claimed tab identifier.
        tab_id: u32,
        /// Competing peers parked by the claim.
        parked_peers: Vec<ClientId>,
        /// Resulting effective tab size after the claim.
        effective_size: CellSize,
    },
    /// A client's viewport dimensions were updated.
    ClientResized {
        /// Resized client identifier.
        client_id: ClientId,
        /// Session name.
        session_name: String,
        /// Active tab identifier.
        tab_id: u32,
        /// New requested cell dimensions.
        size: CellSize,
    },
    /// A client switched to a different tab within its session.
    ClientTabSwitched {
        /// Client identifier.
        client_id: ClientId,
        /// Session name.
        session_name: String,
        /// Previous tab identifier.
        from_tab_id: u32,
        /// New active tab identifier.
        to_tab_id: u32,
    },
}

/// Output of a state-mutating operation on [`crate::ViewportPolicyController`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PolicyTransition {
    /// Ordered viewport actions to dispatch to the Zellij bridge runtime.
    pub actions: Vec<ViewportAction>,
    /// Audit events emitted during this transition.
    pub audit_events: Vec<PolicyAuditEvent>,
}

/// Bounded capacity configuration for [`crate::ViewportPolicyController`].
///
/// # Examples
///
/// ```
/// use ourio_viewport_policy::{DEFAULT_MAX_AUDIT_EVENTS, DEFAULT_MAX_CLIENTS, ViewportPolicyConfig};
///
/// let cfg = ViewportPolicyConfig::default();
/// assert_eq!(cfg.max_clients, DEFAULT_MAX_CLIENTS);
/// assert_eq!(cfg.max_audit_events, DEFAULT_MAX_AUDIT_EVENTS);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportPolicyConfig {
    /// Maximum number of concurrently tracked clients (`1..=MAX_CLIENTS_LIMIT`).
    pub max_clients: usize,
    /// Maximum number of retained audit events (`0..=MAX_AUDIT_EVENTS_LIMIT`;
    /// `0` disables history retention).
    pub max_audit_events: usize,
}

impl Default for ViewportPolicyConfig {
    fn default() -> Self {
        Self {
            max_clients: DEFAULT_MAX_CLIENTS,
            max_audit_events: DEFAULT_MAX_AUDIT_EVENTS,
        }
    }
}
