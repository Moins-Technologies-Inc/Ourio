//! Protocol version negotiation for `ourio.ui.v1` over `zellij pipe`.

use crate::sanitize::sanitize_bounded_error_token;

/// Namespace prefix identifying Ourio native UI plugin bridge pipes.
///
/// Any `zellij pipe` whose name starts with `"ourio.ui"` (case-insensitively)
/// is reserved for the Ourio native UI bridge. All other pipes belong to
/// standard upstream Zellij WASM plugins and pass through untouched.
pub const PROTOCOL_NAMESPACE_PREFIX: &str = "ourio.ui.";

/// Wire protocol identifier for version 1 of the Ourio native UI plugin bridge.
pub const PROTOCOL_V1: &str = "ourio.ui.v1";

/// Maximum number of Unicode scalar values inspected for `ourio.ui*` pipe names.
pub const MAX_PIPE_NAME_LEN: usize = 256;

const RESERVED_PREFIX: &str = "ourio.ui";

/// Supported protocol versions for the Ourio native plugin bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProtocolVersion {
    /// Version 1 (`ourio.ui.v1`).
    V1,
}

impl ProtocolVersion {
    /// Returns the canonical wire string for this protocol version.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_plugin_bridge::{PROTOCOL_V1, ProtocolVersion};
    ///
    /// assert_eq!(ProtocolVersion::V1.as_str(), PROTOCOL_V1);
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V1 => PROTOCOL_V1,
        }
    }
}

/// Classification of an incoming `zellij pipe` name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NegotiationOutcome {
    /// Non-`ourio.ui*` pipe belonging to an unmodified Zellij WASM plugin.
    PassThroughLegacy,
    /// Recognized and supported Ourio UI protocol version.
    Supported(ProtocolVersion),
    /// Recognized `ourio.ui*` namespace with an unsupported or malformed version
    /// (sanitized and capped to [`crate::MAX_ERROR_TOKEN_LEN`] Unicode scalar values).
    Unsupported(String),
}

/// Returns `true` when `pipe_name` falls within the reserved case-insensitive
/// `ourio.ui*` namespace.
#[must_use]
pub(crate) fn is_ourio_namespace(pipe_name: &str) -> bool {
    pipe_name
        .get(..RESERVED_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(RESERVED_PREFIX))
}

/// Classifies a `zellij pipe` name for Ourio native bridge handling.
///
/// Any case-insensitive `ourio.ui*` prefix is reserved and returns
/// [`NegotiationOutcome::Unsupported`] unless it matches [`PROTOCOL_V1`]
/// exactly. Returned unsupported version strings are sanitized and capped to
/// [`crate::MAX_ERROR_TOKEN_LEN`] Unicode scalar values.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::{NegotiationOutcome, PROTOCOL_V1, ProtocolVersion, negotiate_pipe};
///
/// assert_eq!(
///     negotiate_pipe(PROTOCOL_V1),
///     NegotiationOutcome::Supported(ProtocolVersion::V1)
/// );
/// assert_eq!(
///     negotiate_pipe("zellij:strider"),
///     NegotiationOutcome::PassThroughLegacy
/// );
/// assert_eq!(
///     negotiate_pipe("ourio.ui.v2"),
///     NegotiationOutcome::Unsupported("ourio.ui.v2".to_owned())
/// );
/// ```
#[must_use]
pub fn negotiate_pipe(pipe_name: &str) -> NegotiationOutcome {
    if !is_ourio_namespace(pipe_name) {
        return NegotiationOutcome::PassThroughLegacy;
    }
    if pipe_name == PROTOCOL_V1 {
        NegotiationOutcome::Supported(ProtocolVersion::V1)
    } else {
        NegotiationOutcome::Unsupported(sanitize_bounded_error_token(
            pipe_name,
            MAX_PIPE_NAME_LEN,
        ))
    }
}
