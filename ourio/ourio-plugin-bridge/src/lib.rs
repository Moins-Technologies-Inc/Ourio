//! Versioned `ourio.ui.v1` native plugin bridge protocol and fail-closed
//! Zellij 17-permission security gate for Ourio (`OD-7`).
//!
//! Unmodified upstream Zellij WASM plugins sending non-`ourio.ui*` pipe
//! messages pass through untouched as [`BridgeDecision::PassThroughLegacy`].
//! Native UI requests on `ourio.ui.v1` are bounded before JSON parsing,
//! strictly validated with `#[serde(deny_unknown_fields)]`, authorized against
//! the host-authoritative [`PermissionSet`], sanitized against C0/C1/bidi/Cf
//! controls and combining-mark floods, and audited without logging sensitive
//! payload content.

pub mod negotiation;
pub mod permissions;
pub mod policy;
pub mod protocol;
pub mod sanitize;

pub use negotiation::{
    MAX_PIPE_NAME_LEN, NegotiationOutcome, PROTOCOL_NAMESPACE_PREFIX, PROTOCOL_V1,
    ProtocolVersion, negotiate_pipe,
};
pub use permissions::{HostPermissionTable, PermissionSet, PermissionType};
pub use policy::{
    AuthorizedRequest, BridgeDecision, BridgeError, PluginBridgeGate, ScopedSurfaceId,
};
pub use protocol::{
    BridgeEnvelope, DialogAction, FilePickerScope, MAX_ENVELOPE_BYTES,
    MAX_PANE_SNAPSHOT_LINES, MenuItem, NotificationUrgency, PipeFrame, ThemeToken,
    UiRequest, WebMethod, WorkspaceActionKind,
};
pub use sanitize::{
    MAX_BODY_LEN, MAX_COLLECTION_ITEMS, MAX_CONSECUTIVE_COMBINING_MARKS,
    MAX_ERROR_TOKEN_LEN, MAX_ID_LEN, MAX_LABEL_LEN, MAX_URL_LEN, is_valid_identifier,
    is_valid_web_url, sanitize_multiline, sanitize_single_line,
};
