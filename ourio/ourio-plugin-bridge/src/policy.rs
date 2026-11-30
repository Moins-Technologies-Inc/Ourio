//! Fail-closed plugin bridge gate enforcing protocol bounds, host-authoritative
//! Zellij permissions, and zero-secret audit logging.

use std::fmt;

use thiserror::Error;

use crate::negotiation::{
    MAX_PIPE_NAME_LEN, NegotiationOutcome, ProtocolVersion, negotiate_pipe,
};
use crate::permissions::{HostPermissionTable, PermissionSet, PermissionType};
use crate::protocol::{BridgeEnvelope, MAX_ENVELOPE_BYTES, PipeFrame, UiRequest};
use crate::sanitize::{is_valid_identifier, sanitize_bounded_error_token};

/// Errors returned when an `ourio.ui*` pipe frame fails validation or authorization.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BridgeError {
    /// Serialized payload exceeded the hard byte cap before JSON parsing.
    #[error("plugin bridge payload size {size} exceeds limit {limit}")]
    PayloadTooLarge {
        /// Actual payload size in bytes.
        size: usize,
        /// Configured hard byte limit.
        limit: usize,
    },
    /// Frame targeted `ourio.ui*` with an unknown or unsupported protocol version.
    #[error("unsupported ourio plugin bridge protocol version: {version}")]
    UnsupportedProtocolVersion {
        /// Sanitized and bounded unsupported version string.
        version: String,
    },
    /// Envelope JSON could not be parsed or contained forbidden/unknown fields.
    #[error("malformed plugin bridge envelope: {reason}")]
    MalformedEnvelope {
        /// Structural parser failure metadata (no untrusted input tokens echoed).
        reason: String,
    },
    /// An identifier field failed character or length validation.
    #[error("invalid identifier in field `{field}`")]
    InvalidIdentifier {
        /// Name of the offending field.
        field: &'static str,
    },
    /// A required display title or label was empty after sanitization.
    #[error("required text field `{field}` is empty after sanitization")]
    EmptyField {
        /// Name of the offending field.
        field: &'static str,
    },
    /// A collection contained duplicate identifiers.
    #[error("duplicate identifier in `{field}`")]
    DuplicateIdentifier {
        /// Name of the offending field.
        field: &'static str,
    },
    /// A payload field failed domain-specific validation.
    #[error("invalid payload in field `{field}`: {reason}")]
    InvalidPayload {
        /// Name of the offending field.
        field: &'static str,
        /// Static description of the violation.
        reason: &'static str,
    },
    /// A collection field exceeded the maximum allowed element count.
    #[error("collection `{field}` count {count} exceeds limit {limit}")]
    CollectionTooLarge {
        /// Name of the offending field.
        field: &'static str,
        /// Observed item count.
        count: usize,
        /// Configured hard item limit.
        limit: usize,
    },
    /// Sender plugin ID from Zellij host did not match `envelope.plugin_id`.
    #[error("plugin id mismatch: host sender `{expected}` != claimed `{claimed}`")]
    PluginIdMismatch {
        /// Host-authoritative sender plugin ID.
        expected: String,
        /// Sanitized and bounded claimed plugin ID from the untrusted envelope.
        claimed: String,
    },
    /// Plugin is not registered in the host permission table.
    #[error("unknown plugin `{plugin_id}` in host permission table")]
    UnknownPlugin {
        /// Sanitized and bounded host sender plugin ID.
        plugin_id: String,
    },
    /// Host-granted permissions did not satisfy all required Zellij permissions.
    #[error("permission denied for plugin `{plugin_id}` on `{request_kind}`")]
    PermissionDenied {
        /// Host-authoritative plugin ID.
        plugin_id: String,
        /// Static snake_case request kind tag.
        request_kind: &'static str,
        /// Exact list of missing Zellij permissions.
        missing: Vec<PermissionType>,
    },
}

/// Host-scoped UI surface identifier preventing cross-plugin ID collisions.
///
/// Because valid identifiers never contain `'/'`, formatting as
/// `"{plugin_id}/{local_id}"` is collision-free across distinct plugins.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::ScopedSurfaceId;
///
/// let a = ScopedSurfaceId::new("plugin.alpha", "panel-1");
/// let b = ScopedSurfaceId::new("plugin.beta", "panel-1");
/// assert_ne!(a, b);
/// assert_eq!(a.as_scoped_key(), "plugin.alpha/panel-1");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopedSurfaceId {
    /// Host-verified owning plugin identifier.
    pub plugin_id: String,
    /// Plugin-local surface identifier (for example `menu_id` or `panel_id`).
    pub local_id: String,
}

impl ScopedSurfaceId {
    /// Creates a new host-scoped surface identifier.
    #[must_use]
    pub fn new(plugin_id: impl Into<String>, local_id: impl Into<String>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            local_id: local_id.into(),
        }
    }

    /// Returns a collision-free string key (`"{plugin_id}/{local_id}"`).
    #[must_use]
    pub fn as_scoped_key(&self) -> String {
        format!("{}/{}", self.plugin_id, self.local_id)
    }
}

impl fmt::Display for ScopedSurfaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.plugin_id, self.local_id)
    }
}

/// A validated, sanitized, and permission-authorized native UI request ready for
/// host dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedRequest {
    /// Host-verified plugin identifier.
    pub plugin_id: String,
    /// Validated request correlation identifier.
    pub request_id: String,
    /// Negotiated protocol version.
    pub protocol: ProtocolVersion,
    /// Sanitized native UI request payload.
    pub request: UiRequest,
    /// Required Zellij permissions that were verified against the host grant.
    pub required_permissions: &'static [PermissionType],
    /// Whether the host UI must obtain explicit user consent before executing.
    pub requires_user_consent: bool,
}

impl AuthorizedRequest {
    /// Returns the host-scoped surface identifier `(plugin_id, local_id)` when
    /// this request targets a named UI surface, preventing cross-plugin ID
    /// collisions in host dispatch.
    #[must_use]
    pub fn scoped_surface_id(&self) -> Option<ScopedSurfaceId> {
        self.request
            .local_surface_id()
            .map(|local_id| ScopedSurfaceId::new(self.plugin_id.clone(), local_id))
    }
}

/// Outcome of evaluating an incoming `zellij pipe` frame through [`PluginBridgeGate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeDecision {
    /// Non-`ourio.ui*` pipe message; pass through untouched to legacy Zellij WASM
    /// plugin routing.
    PassThroughLegacy,
    /// Authorized `ourio.ui.v1` request ready for native Rio UI dispatch.
    Dispatch(AuthorizedRequest),
}

/// Fail-closed security gate for `ourio.ui.v1` messages over `zellij pipe`.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::{
///     BridgeDecision, BridgeEnvelope, PROTOCOL_V1, PermissionSet, PermissionType,
///     PipeFrame, PluginBridgeGate, UiRequest,
/// };
///
/// let gate = PluginBridgeGate::new();
/// let envelope = BridgeEnvelope {
///     protocol: PROTOCOL_V1.to_owned(),
///     plugin_id: "plugin.demo".to_owned(),
///     request_id: "req-1".to_owned(),
///     payload: UiRequest::SetStatusWidget {
///         widget_id: "w1".to_owned(),
///         text: "Ready".to_owned(),
///         tooltip: None,
///     },
/// };
/// let frame = PipeFrame {
///     pipe_name: PROTOCOL_V1.to_owned(),
///     payload: serde_json::to_vec(&envelope).unwrap(),
/// };
/// let granted = PermissionSet::from_iter([PermissionType::ReadApplicationState]);
/// let decision = gate.evaluate("plugin.demo", &frame, granted).unwrap();
/// assert!(matches!(decision, BridgeDecision::Dispatch(_)));
/// ```
#[derive(Debug, Default, Clone, Copy)]
pub struct PluginBridgeGate {
    max_envelope_bytes: usize,
}

impl PluginBridgeGate {
    /// Creates a gate using the default 64 KiB envelope byte limit.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_envelope_bytes: MAX_ENVELOPE_BYTES,
        }
    }

    /// Creates a gate with a custom envelope byte cap (clamped to at most
    /// [`MAX_ENVELOPE_BYTES`]).
    #[must_use]
    pub const fn with_max_envelope_bytes(limit: usize) -> Self {
        let clamped = if limit > MAX_ENVELOPE_BYTES {
            MAX_ENVELOPE_BYTES
        } else {
            limit
        };
        Self {
            max_envelope_bytes: clamped,
        }
    }

    /// Evaluates a `zellij pipe` frame using a host-authoritative [`HostPermissionTable`].
    ///
    /// Legacy non-`ourio.ui*` frames pass through untouched even for plugins not
    /// present in `table`. Any `ourio.ui*` frame from an unregistered plugin fails
    /// closed with [`BridgeError::UnknownPlugin`].
    ///
    /// # Errors
    ///
    /// Returns [`BridgeError::UnknownPlugin`] if `sender_plugin_id` is not registered
    /// in `table`, or any [`BridgeError`] returned by [`Self::evaluate`].
    pub fn evaluate_with_table(
        &self,
        sender_plugin_id: &str,
        frame: &PipeFrame,
        table: &HostPermissionTable,
    ) -> Result<BridgeDecision, BridgeError> {
        let audit_plugin_id = if is_valid_identifier(sender_plugin_id) {
            sender_plugin_id
        } else {
            "invalid"
        };

        if matches!(
            negotiate_pipe(&frame.pipe_name),
            NegotiationOutcome::PassThroughLegacy
        ) {
            tracing::debug!(
                plugin_id = audit_plugin_id,
                request_kind = "legacy",
                outcome = "pass_through_legacy",
                "passing through non-ourio zellij pipe frame"
            );
            return Ok(BridgeDecision::PassThroughLegacy);
        }

        let Some(granted) = table.get(sender_plugin_id) else {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = "unknown",
                outcome = "denied_unknown_plugin",
                "rejected ourio.ui frame from unregistered plugin"
            );
            return Err(BridgeError::UnknownPlugin {
                plugin_id: sanitize_bounded_error_token(
                    sender_plugin_id,
                    MAX_PIPE_NAME_LEN,
                ),
            });
        };

        self.evaluate(sender_plugin_id, frame, granted)
    }

    /// Evaluates a `zellij pipe` frame against the host-authoritative `granted`
    /// [`PermissionSet`] for `sender_plugin_id`.
    ///
    /// # Errors
    ///
    /// Returns:
    /// - [`BridgeError::UnsupportedProtocolVersion`] for unsupported `ourio.ui*`
    ///   pipe names or envelope protocol strings.
    /// - [`BridgeError::PayloadTooLarge`] when the frame or stdin payload exceeds
    ///   the configured byte limit.
    /// - [`BridgeError::InvalidIdentifier`] when `sender_plugin_id`, `request_id`,
    ///   or any payload identifier/icon/URL fails validation.
    /// - [`BridgeError::MalformedEnvelope`] when the JSON envelope is syntactically
    ///   invalid or contains unknown fields.
    /// - [`BridgeError::PluginIdMismatch`] when `envelope.plugin_id` does not match
    ///   `sender_plugin_id`.
    /// - [`BridgeError::PermissionDenied`] when `granted` lacks one or more required
    ///   Zellij permissions.
    /// - [`BridgeError::EmptyField`], [`BridgeError::DuplicateIdentifier`],
    ///   [`BridgeError::CollectionTooLarge`], or [`BridgeError::InvalidPayload`] when
    ///   payload validation fails.
    pub fn evaluate(
        &self,
        sender_plugin_id: &str,
        frame: &PipeFrame,
        granted: PermissionSet,
    ) -> Result<BridgeDecision, BridgeError> {
        let audit_plugin_id = if is_valid_identifier(sender_plugin_id) {
            sender_plugin_id
        } else {
            "invalid"
        };

        let version = match negotiate_pipe(&frame.pipe_name) {
            NegotiationOutcome::PassThroughLegacy => {
                tracing::debug!(
                    plugin_id = audit_plugin_id,
                    request_kind = "legacy",
                    outcome = "pass_through_legacy",
                    "passing through non-ourio zellij pipe frame"
                );
                return Ok(BridgeDecision::PassThroughLegacy);
            }
            NegotiationOutcome::Unsupported(bad_version) => {
                tracing::warn!(
                    plugin_id = audit_plugin_id,
                    request_kind = "unknown",
                    outcome = "rejected_unsupported_version",
                    "rejected unsupported ourio.ui protocol version"
                );
                return Err(BridgeError::UnsupportedProtocolVersion {
                    version: bad_version,
                });
            }
            NegotiationOutcome::Supported(v) => v,
        };

        if frame.payload.len() > self.max_envelope_bytes {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = "unknown",
                outcome = "rejected_payload_too_large",
                "rejected oversized ourio.ui envelope before parsing"
            );
            return Err(BridgeError::PayloadTooLarge {
                size: frame.payload.len(),
                limit: self.max_envelope_bytes,
            });
        }

        if !is_valid_identifier(sender_plugin_id) {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = "unknown",
                outcome = "rejected_invalid_identifier",
                "rejected ourio.ui frame with invalid sender plugin_id"
            );
            return Err(BridgeError::InvalidIdentifier {
                field: "sender_plugin_id",
            });
        }

        let mut envelope: BridgeEnvelope = serde_json::from_slice(&frame.payload)
            .map_err(|err| {
                tracing::warn!(
                    plugin_id = audit_plugin_id,
                    request_kind = "unknown",
                    outcome = "rejected_malformed_envelope",
                    "rejected malformed ourio.ui JSON envelope"
                );
                BridgeError::MalformedEnvelope {
                    reason: format_json_error(&err),
                }
            })?;

        let request_kind = envelope.payload.request_kind();

        if envelope.protocol != version.as_str() {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = request_kind,
                outcome = "rejected_protocol_mismatch",
                "rejected ourio.ui envelope with mismatched protocol version"
            );
            return Err(BridgeError::UnsupportedProtocolVersion {
                version: sanitize_bounded_error_token(
                    &envelope.protocol,
                    MAX_PIPE_NAME_LEN,
                ),
            });
        }

        if envelope.plugin_id != sender_plugin_id {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = request_kind,
                outcome = "rejected_plugin_id_mismatch",
                "rejected ourio.ui frame with spoofed plugin_id"
            );
            return Err(BridgeError::PluginIdMismatch {
                expected: sender_plugin_id.to_owned(),
                claimed: sanitize_bounded_error_token(
                    &envelope.plugin_id,
                    MAX_PIPE_NAME_LEN,
                ),
            });
        }

        if !is_valid_identifier(&envelope.request_id) {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = request_kind,
                outcome = "rejected_invalid_identifier",
                "rejected ourio.ui frame with invalid request_id"
            );
            return Err(BridgeError::InvalidIdentifier {
                field: "request_id",
            });
        }

        let required = envelope.payload.required_permissions();
        let missing = granted.missing_from(required);
        if !missing.is_empty() {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = request_kind,
                outcome = "denied_permission",
                missing_count = missing.len(),
                "denied ourio.ui request due to missing Zellij permissions"
            );
            return Err(BridgeError::PermissionDenied {
                plugin_id: sender_plugin_id.to_owned(),
                request_kind,
                missing,
            });
        }

        if let Err(err) = envelope.payload.validate_and_sanitize() {
            tracing::warn!(
                plugin_id = audit_plugin_id,
                request_kind = request_kind,
                outcome = "rejected_invalid_payload",
                "rejected ourio.ui request with invalid payload"
            );
            return Err(err);
        }

        let requires_user_consent = envelope.payload.requires_user_consent();

        tracing::info!(
            plugin_id = audit_plugin_id,
            request_kind = request_kind,
            outcome = "allowed",
            requires_user_consent = requires_user_consent,
            "authorized ourio.ui plugin bridge request"
        );

        Ok(BridgeDecision::Dispatch(AuthorizedRequest {
            plugin_id: envelope.plugin_id,
            request_id: envelope.request_id,
            protocol: version,
            request: envelope.payload,
            required_permissions: required,
            requires_user_consent,
        }))
    }
}

fn format_json_error(err: &serde_json::Error) -> String {
    let kind = match err.classify() {
        serde_json::error::Category::Io => "io",
        serde_json::error::Category::Syntax => "syntax",
        serde_json::error::Category::Data => "data",
        serde_json::error::Category::Eof => "eof",
    };
    format!(
        "{kind} error at line {}, column {}",
        err.line(),
        err.column()
    )
}
