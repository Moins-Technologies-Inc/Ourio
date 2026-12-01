//! Typed errors returned by the multi-client viewport policy engine.

use ourio_zellij_bridge::BridgeError;

/// Errors returned by [`crate::ViewportPolicyController`], [`crate::ClientId`],
/// [`crate::CellSize`], and [`crate::ViewportPolicyConfig`] validation.
///
/// # Examples
///
/// ```
/// use ourio_viewport_policy::{CellSize, ViewportPolicyError};
///
/// let err = CellSize::new(0, 24).unwrap_err();
/// assert!(matches!(
///     err,
///     ViewportPolicyError::InvalidCellSize { cols: 0, rows: 24 }
/// ));
/// ```
#[derive(Debug, thiserror::Error)]
pub enum ViewportPolicyError {
    /// Client identifier failed strict safety validation.
    #[error("invalid client id: {reason}")]
    InvalidClientId {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Terminal cell dimensions must have non-zero columns and rows.
    #[error("invalid cell size {cols}x{rows}: cols and rows must both be > 0")]
    InvalidCellSize {
        /// Rejected column count.
        cols: u16,
        /// Rejected row count.
        rows: u16,
    },

    /// Policy configuration contained an invalid bound (for example `max_clients == 0`).
    #[error("invalid viewport policy config: {reason}")]
    InvalidConfig {
        /// Static validation failure reason.
        reason: &'static str,
    },

    /// Underlying `ourio-zellij-bridge` validation error (such as an invalid session name).
    #[error("zellij bridge validation error: {0}")]
    Bridge(#[from] BridgeError),

    /// Client identifier is already registered in the controller.
    #[error("client `{client_id}` is already attached")]
    DuplicateClient {
        /// Conflicting client identifier.
        client_id: String,
    },

    /// Referenced client identifier is not currently attached.
    #[error("client `{client_id}` is not attached")]
    UnknownClient {
        /// Unknown client identifier.
        client_id: String,
    },

    /// Client registry reached its configured maximum capacity.
    #[error("client registry capacity exceeded: max {max} attached clients")]
    CapacityExceeded {
        /// Configured maximum number of tracked clients.
        max: usize,
    },

    /// A non-visible client attempted to claim the active viewport.
    #[error("client `{client_id}` is not visible and cannot claim the viewport")]
    ClientNotVisible {
        /// Client identifier that attempted to claim the viewport.
        client_id: String,
    },
}
