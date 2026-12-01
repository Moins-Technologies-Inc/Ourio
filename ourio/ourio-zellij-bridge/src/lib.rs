//! Phase 1 Zellij bridge host-side client, `ourio.zellij.bridge.v1` event/pipe
//! protocol codec, live state synchronizer, and crash/disconnect recovery
//! controller for Ourio (`OUR-M2-2`).
//!
//! Targets stock `zellij v0.46.1+` with zero Zellij fork modifications.
//!
//! # Examples
//!
//! ```
//! use ourio_zellij_bridge::{
//!     BRIDGE_SCHEMA_V1, BridgeState, SessionLifecycleState, ZellijBridgeClient,
//! };
//!
//! let mut state = BridgeState::new();
//! let raw = br#"{"schema":"ourio.zellij.bridge.v1","session":"work-1","seq":1,"event":{"type":"session_lifecycle","state":"started"}}"#;
//! let snap = state.apply_raw_event(raw)?;
//! assert_eq!(snap.lifecycle, SessionLifecycleState::Started);
//!
//! let args = ZellijBridgeClient::build_go_to_tab_args("work-1", 1)?;
//! assert_eq!(args.first().and_then(|s| s.to_str()), Some("--session=work-1"));
//! assert_eq!(BRIDGE_SCHEMA_V1, "ourio.zellij.bridge.v1");
//! # Ok::<(), ourio_zellij_bridge::BridgeError>(())
//! ```

pub mod client;
pub mod commands;
pub mod error;
pub mod protocol;
pub mod recovery;
pub mod sanitize;
pub mod state;

pub use client::{DEFAULT_COMMAND_TIMEOUT, ZellijBridgeClient};
pub use commands::{FocusDirection, SessionSummary, SplitDirection, parse_list_sessions_output};
pub use error::BridgeError;
pub use protocol::{
    AttentionKind, BRIDGE_PIPE_NAME, BRIDGE_SCHEMA_V1, BridgeEvent, BridgeEventEnvelope,
    BridgePipeCommand, MAX_EVENT_PAYLOAD_BYTES, MAX_PIPE_PAYLOAD_BYTES, PaneInfo,
    SessionLifecycleState, TabInfo, encode_pipe_command, parse_bridge_event,
};
pub use recovery::{
    BackoffPolicy, BridgeHealth, BridgeRecoveryController, DisconnectReason, PLAIN_SHELL_CLI_FLAG,
    RecoveryOption, RecoveryPlan,
};
pub use sanitize::{
    MAX_NAME_LEN, MAX_TITLE_LEN, sanitize_title, validate_pane_id, validate_pane_name,
    validate_session_name, validate_tab_name,
};
pub use state::{
    BridgeState, MAX_PANES_PER_TAB, MAX_TABS_PER_SESSION, MAX_TRACKED_SESSIONS, PaneSnapshot,
    SessionSnapshot, TabSnapshot,
};
