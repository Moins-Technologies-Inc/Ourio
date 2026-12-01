//! Typed error definitions for `ourio-switcher`.

use ourio_workspace::WorkspaceId;
use thiserror::Error;

/// Errors returned by switcher, channel, and picker operations.
///
/// # Examples
///
/// ```
/// use ourio_switcher::SwitcherError;
///
/// let err = SwitcherError::ChannelFull { capacity: 16 };
/// assert!(err.to_string().contains("16"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SwitcherError {
    /// A Zellij session name failed validation.
    #[error("invalid session name: {reason}")]
    InvalidSessionName {
        /// Human-readable validation failure reason.
        reason: &'static str,
    },

    /// Requested workspace identifier does not exist in the current snapshot.
    #[error("workspace '{id}' was not found")]
    WorkspaceNotFound {
        /// Missing workspace identifier.
        id: WorkspaceId,
    },

    /// Selection index exceeded the current filtered item count.
    #[error("index {index} is out of bounds for {len} item(s)")]
    IndexOutOfBounds {
        /// Requested zero-based index.
        index: usize,
        /// Current number of items.
        len: usize,
    },

    /// Bounded update channel capacity must be at least 1.
    #[error("bounded event channel capacity must be greater than zero")]
    InvalidChannelCapacity,

    /// Non-blocking send rejected because the bounded queue is full.
    #[error("switcher event channel is full (capacity {capacity})")]
    ChannelFull {
        /// Maximum number of queued events.
        capacity: usize,
    },

    /// Receiving end of the switcher event channel has been dropped.
    #[error("switcher event channel receiver is disconnected")]
    ChannelDisconnected,
}
