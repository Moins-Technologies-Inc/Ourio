//! `ourio.zellij.bridge.v1` event and pipe protocol codec.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::BridgeError;
use crate::sanitize::{
    sanitize_error_detail, sanitize_title, validate_pane_id, validate_session_name,
};

/// Versioned schema identifier shared across Ourio Zellij bridge events and
/// `zellij pipe --name ourio-bridge` commands.
pub const BRIDGE_SCHEMA_V1: &str = "ourio.zellij.bridge.v1";

/// Pipe name used with `zellij --session=<session> pipe --name ourio-bridge -- <json>`.
pub const BRIDGE_PIPE_NAME: &str = "ourio-bridge";

/// Maximum accepted byte size for a single incoming bridge event payload (64 KiB).
pub const MAX_EVENT_PAYLOAD_BYTES: usize = 64 * 1024;

/// Maximum emitted byte size for an outgoing pipe command payload (16 KiB).
pub const MAX_PIPE_PAYLOAD_BYTES: usize = 16 * 1024;

/// Incoming `ourio.zellij.bridge.v1` event envelope emitted by the Zellij
/// background bridge plugin.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::{BRIDGE_SCHEMA_V1, parse_bridge_event};
///
/// let raw = br#"{"schema":"ourio.zellij.bridge.v1","session":"work-1","seq":1,"event":{"type":"session_lifecycle","state":"started"}}"#;
/// let env = parse_bridge_event(raw)?;
/// assert_eq!(env.schema, BRIDGE_SCHEMA_V1);
/// assert_eq!(env.session, "work-1");
/// # Ok::<(), ourio_zellij_bridge::BridgeError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeEventEnvelope {
    /// Protocol schema version (must equal [`BRIDGE_SCHEMA_V1`]).
    pub schema: String,
    /// Validated Zellij session name that produced the event.
    pub session: String,
    /// Monotonic event sequence number within the session.
    #[serde(default)]
    pub seq: u64,
    /// Typed event payload.
    pub event: BridgeEvent,
}

/// Typed bridge event variants emitted over the `ourio.zellij.bridge.v1` side channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeEvent {
    /// Full or refreshed tab list snapshot for the session.
    TabUpdate {
        /// Current tabs reported by Zellij.
        tabs: Vec<TabInfo>,
    },
    /// Pane list snapshot for a specific tab.
    PaneUpdate {
        /// Stable Zellij tab identifier.
        tab_id: u32,
        /// Current panes in the tab.
        panes: Vec<PaneInfo>,
    },
    /// Focus moved to a tab and optionally a specific pane.
    FocusChanged {
        /// Active tab identifier.
        tab_id: u32,
        /// Newly focused pane identifier, if any.
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Tab or pane title changed.
    TitleChanged {
        /// Owning tab identifier.
        tab_id: u32,
        /// Pane identifier when renaming a pane; `None` when renaming a tab.
        #[serde(default)]
        pane_id: Option<String>,
        /// Sanitized title text.
        title: String,
    },
    /// Attention or bell badge toggled on a tab or pane.
    Attention {
        /// Owning tab identifier.
        tab_id: u32,
        /// Optional pane identifier that raised attention.
        #[serde(default)]
        pane_id: Option<String>,
        /// Kind of attention event.
        kind: AttentionKind,
        /// Whether the attention badge is active (`true`) or cleared (`false`).
        active: bool,
    },
    /// Session lifecycle transition.
    SessionLifecycle {
        /// New lifecycle state.
        state: SessionLifecycleState,
    },
}

/// Tab metadata carried in [`BridgeEvent::TabUpdate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabInfo {
    /// Stable Zellij tab identifier.
    pub id: u32,
    /// Zero-based visual tab position.
    pub position: usize,
    /// Sanitized tab title.
    pub name: String,
    /// Whether this tab is currently active.
    pub active: bool,
    /// Whether this tab currently has an active attention badge.
    #[serde(default)]
    pub attention: bool,
}

/// Pane metadata carried in [`BridgeEvent::PaneUpdate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneInfo {
    /// Validated Zellij pane identifier (`terminal_<id>` or `plugin_<id>`).
    pub id: String,
    /// Sanitized pane title.
    pub title: String,
    /// Whether the pane hosts a Zellij plugin rather than a terminal.
    #[serde(default)]
    pub is_plugin: bool,
    /// Whether this pane currently holds focus.
    #[serde(default)]
    pub is_focused: bool,
    /// Whether this pane is floating.
    #[serde(default)]
    pub is_floating: bool,
    /// Whether the pane's command has exited.
    #[serde(default)]
    pub exited: bool,
}

/// Classification of an attention/bell badge reported by Zellij.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionKind {
    /// Terminal bell (`BEL` / `0x07`).
    Bell,
    /// Background output or command completion activity.
    Activity,
    /// Explicit notification emitted by a pane or plugin.
    Notification,
}

/// Session lifecycle states reported by the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionLifecycleState {
    /// Session started and bridge plugin initialized.
    Started,
    /// Client attached to the session.
    Attached,
    /// Client detached from the session while server continues running.
    Detached,
    /// Session server exited.
    Exited,
}

/// Outgoing `ourio.zellij.bridge.v1` pipe command envelope, wire-compatible
/// with `ourio-theme-sync`'s `set_theme` pipe command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgePipeCommand {
    /// Schema version (`ourio.zellij.bridge.v1`).
    pub schema: String,
    /// Operation name (for example `set_theme`, `ping`, `sync_state`).
    pub op: String,
    /// Structured JSON arguments object.
    pub args: Value,
}

/// Parses and validates an incoming `ourio.zellij.bridge.v1` JSON event payload.
///
/// Enforces [`MAX_EVENT_PAYLOAD_BYTES`], verifies the schema version and
/// session/pane identifiers, and sanitizes all untrusted tab and pane titles.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::{BridgeEvent, SessionLifecycleState, parse_bridge_event};
///
/// let raw = br#"{"schema":"ourio.zellij.bridge.v1","session":"dev","seq":4,"event":{"type":"session_lifecycle","state":"attached"}}"#;
/// let env = parse_bridge_event(raw)?;
/// assert_eq!(env.seq, 4);
/// assert!(matches!(env.event, BridgeEvent::SessionLifecycle { state: SessionLifecycleState::Attached }));
/// # Ok::<(), ourio_zellij_bridge::BridgeError>(())
/// ```
///
/// # Errors
///
/// Returns [`BridgeError::PayloadTooLarge`], [`BridgeError::ProtocolParse`],
/// [`BridgeError::InvalidSchema`], [`BridgeError::InvalidSessionName`], or
/// [`BridgeError::InvalidPaneId`].
pub fn parse_bridge_event(raw: &[u8]) -> Result<BridgeEventEnvelope, BridgeError> {
    if raw.len() > MAX_EVENT_PAYLOAD_BYTES {
        return Err(BridgeError::PayloadTooLarge {
            size: raw.len(),
            max: MAX_EVENT_PAYLOAD_BYTES,
        });
    }

    let envelope: BridgeEventEnvelope =
        serde_json::from_slice(raw).map_err(|err| BridgeError::ProtocolParse {
            message: sanitize_error_detail(&err.to_string()),
        })?;

    validate_and_sanitize_envelope(envelope)
}

/// Validates schema, session name, and pane identifiers on a
/// [`BridgeEventEnvelope`] and sanitizes all untrusted tab/pane titles in place.
pub(crate) fn validate_and_sanitize_envelope(
    mut envelope: BridgeEventEnvelope,
) -> Result<BridgeEventEnvelope, BridgeError> {
    if envelope.schema != BRIDGE_SCHEMA_V1 {
        return Err(BridgeError::InvalidSchema {
            expected: BRIDGE_SCHEMA_V1,
            found: sanitize_error_detail(&envelope.schema),
        });
    }

    validate_session_name(&envelope.session)?;

    match &mut envelope.event {
        BridgeEvent::TabUpdate { tabs } => {
            for tab in tabs {
                tab.name = sanitize_title(&tab.name);
            }
        }
        BridgeEvent::PaneUpdate { panes, .. } => {
            for pane in panes {
                validate_pane_id(&pane.id)?;
                pane.title = sanitize_title(&pane.title);
            }
        }
        BridgeEvent::FocusChanged { pane_id, .. } => {
            if let Some(id) = pane_id.as_deref() {
                validate_pane_id(id)?;
            }
        }
        BridgeEvent::TitleChanged { pane_id, title, .. } => {
            if let Some(id) = pane_id.as_deref() {
                validate_pane_id(id)?;
            }
            *title = sanitize_title(title);
        }
        BridgeEvent::Attention { pane_id, .. } => {
            if let Some(id) = pane_id.as_deref() {
                validate_pane_id(id)?;
            }
        }
        BridgeEvent::SessionLifecycle { .. } => {}
    }

    Ok(envelope)
}

/// Encodes an outgoing `ourio.zellij.bridge.v1` pipe command JSON payload.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::encode_pipe_command;
/// use serde_json::json;
///
/// let json_str = encode_pipe_command("ping", json!({ "seq": 1 }))?;
/// assert!(json_str.contains("ourio.zellij.bridge.v1"));
/// # Ok::<(), ourio_zellij_bridge::BridgeError>(())
/// ```
///
/// # Errors
///
/// Returns [`BridgeError::InvalidPipePayload`] if `op` is invalid or cannot be
/// serialized, or [`BridgeError::PayloadTooLarge`] if the encoded JSON exceeds
/// [`MAX_PIPE_PAYLOAD_BYTES`].
pub fn encode_pipe_command(op: &str, args: Value) -> Result<String, BridgeError> {
    if op.is_empty()
        || op.len() > 64
        || op.starts_with('-')
        || !op
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(BridgeError::InvalidPipePayload {
            reason: "pipe op must be 1..=64 safe ASCII identifier bytes",
        });
    }

    let cmd = BridgePipeCommand {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        op: op.to_owned(),
        args,
    };
    let encoded = serde_json::to_string(&cmd).map_err(|_| BridgeError::InvalidPipePayload {
        reason: "failed to serialize pipe command JSON",
    })?;
    if encoded.len() > MAX_PIPE_PAYLOAD_BYTES {
        return Err(BridgeError::PayloadTooLarge {
            size: encoded.len(),
            max: MAX_PIPE_PAYLOAD_BYTES,
        });
    }
    Ok(encoded)
}
